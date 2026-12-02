//! The draft an editor writes (spec 022 phase 2): one set of documents beside
//! the current release. It is copied from the current release the first time
//! it is touched after that release became current, and it never changes what
//! the deployment serves — publishing it is phase 3.

use std::collections::BTreeMap;

use anyhow::{Context, anyhow};
use tokio_postgres::Transaction;

use super::db::connect;
use super::{NO_CURRENT_RELEASE, is_document_path};

/// The largest document a draft keeps.
/// Below the 64 KiB an MCP call's arguments may carry, so a document
/// that is kept can always be written whole.
pub const MAX_DOCUMENT_BYTES: usize = 60 * 1024;
/// The most documents a draft keeps.
pub const MAX_DOCUMENTS: i64 = 2_000;

/// What is wrong with a document an editor wants to write, before any
/// statement runs; `None` when nothing is.
pub fn refusal(path: &str, content: &str) -> Option<String> {
    if !is_document_path(path) {
        return Some(format!(
            "`{path}` is not a document path: `/`-separated names, none empty, `.` or `..`, \
             with no leading or trailing `/` (e.g. `databases/default/tables/tables.yaml`)"
        ));
    }
    if content.len() > MAX_DOCUMENT_BYTES {
        return Some(format!(
            "`{path}` is {} bytes; a document is at most {MAX_DOCUMENT_BYTES} bytes",
            content.len()
        ));
    }
    // A metadata directory also holds text that is not YAML — knowledge
    // written as Markdown — so only a `.yaml` document must parse as one.
    let yaml = path.ends_with(".yaml") || path.ends_with(".yml");
    if yaml && let Err(error) = serde_yaml::from_str::<serde_yaml::Value>(content) {
        return Some(format!("`{path}` is not YAML: {error}"));
    }
    None
}

/// How a document differs from the current release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Changed,
    Deleted,
}

/// One document the draft has differently from the current release.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Change {
    pub path: String,
    pub kind: ChangeKind,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// Copy the current release into the draft unless the draft was already
/// copied from it. Runs inside the caller's transaction, under a lock that
/// makes two first touches copy once.
async fn seed(transaction: &Transaction<'_>) -> anyhow::Result<i64> {
    transaction
        .batch_execute("LOCK TABLE donat_config.draft_seeded_from IN EXCLUSIVE MODE")
        .await
        .context("is `donat migrate` applied? the configuration draft is missing")?;
    let current: i64 = transaction
        .query_opt("SELECT release FROM donat_config.current", &[])
        .await?
        .ok_or_else(|| anyhow!(NO_CURRENT_RELEASE))?
        .get(0);
    let seeded: Option<i64> = transaction
        .query_opt("SELECT release FROM donat_config.draft_seeded_from", &[])
        .await?
        .map(|row| row.get(0));
    if seeded == Some(current) {
        return Ok(current);
    }
    transaction
        .execute("DELETE FROM donat_config.draft_document", &[])
        .await?;
    transaction
        .execute(
            "INSERT INTO donat_config.draft_document (path, content, updated_by)
             SELECT d.path, d.content, r.created_by
               FROM donat_config.release_document d
               JOIN donat_config.release r ON r.number = d.release
              WHERE d.release = $1",
            &[&current],
        )
        .await?;
    transaction
        .execute(
            "INSERT INTO donat_config.draft_seeded_from (release) VALUES ($1)
             ON CONFLICT (singleton) DO UPDATE SET release = EXCLUDED.release",
            &[&current],
        )
        .await?;
    Ok(current)
}

/// The draft's documents and their sizes in bytes, by path.
pub async fn list(database_url: &str) -> anyhow::Result<Vec<(String, usize)>> {
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    seed(&transaction).await?;
    let rows = transaction
        .query(
            "SELECT path, octet_length(content) FROM donat_config.draft_document ORDER BY path",
            &[],
        )
        .await?;
    transaction.commit().await?;
    Ok(rows
        .iter()
        .map(|row| (row.get(0), row.get::<_, i32>(1) as usize))
        .collect())
}

/// One document of the draft, or `None` when it has none at `path`.
pub async fn read(database_url: &str, path: &str) -> anyhow::Result<Option<String>> {
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    seed(&transaction).await?;
    let row = transaction
        .query_opt(
            "SELECT content FROM donat_config.draft_document WHERE path = $1",
            &[&path],
        )
        .await?;
    transaction.commit().await?;
    Ok(row.map(|row| row.get(0)))
}

/// Write one document of the draft, journalled under `actor`. Refused, with
/// nothing written, when [`refusal`] says why or the draft is full.
pub async fn write(
    database_url: &str,
    path: &str,
    content: &str,
    actor: &str,
) -> anyhow::Result<()> {
    write_all(
        database_url,
        &[(path.to_string(), content.to_string())],
        actor,
    )
    .await
}

/// Write several documents of the draft in one transaction, each journalled
/// under `actor`: all of them, or — when one is refused — none.
pub async fn write_all(
    database_url: &str,
    documents: &[(String, String)],
    actor: &str,
) -> anyhow::Result<()> {
    for (path, content) in documents {
        if let Some(refusal) = refusal(path, content) {
            anyhow::bail!(refusal);
        }
    }
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    seed(&transaction).await?;
    write_in(&transaction, documents, actor).await?;
    transaction.commit().await?;
    Ok(())
}

/// Read the whole draft, let `verb` say what to change, and write that — in
/// one transaction under the draft's lock, so an edit made at the same time
/// waits for this one and reads what it wrote.
pub async fn edit(
    database_url: &str,
    actor: &str,
    verb: impl FnOnce(&BTreeMap<String, String>) -> Result<Vec<super::verbs::Edit>, String>,
) -> anyhow::Result<Vec<super::verbs::Edit>> {
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    seed(&transaction).await?;
    let documents: BTreeMap<String, String> = transaction
        .query("SELECT path, content FROM donat_config.draft_document", &[])
        .await?
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    let edits = verb(&documents).map_err(|refusal| anyhow!(refusal))?;
    // An edit that leaves nothing deletes the document.
    let (deletes, edits_kept): (Vec<_>, Vec<_>) =
        edits.iter().partition(|edit| edit.after.is_empty());
    if !deletes.is_empty() {
        refuse_while_queued(&transaction).await?;
    }
    for edit in deletes {
        let deleted = transaction
            .execute(
                "DELETE FROM donat_config.draft_document WHERE path = $1",
                &[&edit.path],
            )
            .await?;
        if deleted > 0 {
            transaction
                .execute(
                    "INSERT INTO donat_config.journal (actor, action, path) VALUES ($1, 'draft_deleted', $2)",
                    &[&actor, &edit.path],
                )
                .await?;
        }
    }
    let writes: Vec<(String, String)> = edits_kept
        .iter()
        .map(|edit| (edit.path.clone(), edit.after.clone()))
        .collect();
    for (path, content) in &writes {
        if let Some(refusal) = refusal(path, content) {
            anyhow::bail!(refusal);
        }
    }
    write_in(&transaction, &writes, actor).await?;
    transaction.commit().await?;
    Ok(edits)
}

/// A release waiting for the applier was copied from the draft: the draft is
/// not written until the applier has decided, so what it decides about is
/// what the editor saw.
async fn refuse_while_queued(transaction: &Transaction<'_>) -> anyhow::Result<()> {
    if let Some(row) = transaction
        .query_opt(
            "SELECT number FROM donat_config.release WHERE state = 'queued'",
            &[],
        )
        .await?
    {
        let number: i64 = row.get(0);
        anyhow::bail!(
            "release {number} is waiting for the applier; the draft changes again once it is \
             applied or refused (config_releases says which)"
        );
    }
    Ok(())
}

async fn write_in(
    transaction: &Transaction<'_>,
    documents: &[(String, String)],
    actor: &str,
) -> anyhow::Result<()> {
    if !documents.is_empty() {
        refuse_while_queued(transaction).await?;
    }
    for (path, content) in documents {
        let (documents, present): (i64, bool) = {
            let row = transaction
                .query_one(
                    "SELECT count(*), bool_or(path = $1) IS TRUE FROM donat_config.draft_document",
                    &[&path],
                )
                .await?;
            (row.get(0), row.get(1))
        };
        if !present && documents >= MAX_DOCUMENTS {
            anyhow::bail!(
                "the draft already has {documents} documents, the most it keeps; \
                 delete one before adding `{path}`"
            );
        }
        transaction
            .execute(
                "INSERT INTO donat_config.draft_document (path, content, updated_by) VALUES ($1, $2, $3)
                 ON CONFLICT (path) DO UPDATE
                   SET content = EXCLUDED.content, updated_by = EXCLUDED.updated_by, updated_at = now()",
                &[&path, &content, &actor],
            )
            .await?;
        transaction
            .execute(
                "INSERT INTO donat_config.journal (actor, action, path) VALUES ($1, 'draft_written', $2)",
                &[&actor, &path],
            )
            .await?;
    }
    Ok(())
}

/// Delete one document of the draft, journalled under `actor`; `false` when
/// the draft had none at `path`.
pub async fn delete(database_url: &str, path: &str, actor: &str) -> anyhow::Result<bool> {
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    seed(&transaction).await?;
    refuse_while_queued(&transaction).await?;
    let deleted = transaction
        .execute(
            "DELETE FROM donat_config.draft_document WHERE path = $1",
            &[&path],
        )
        .await?
        > 0;
    if deleted {
        transaction
            .execute(
                "INSERT INTO donat_config.journal (actor, action, path) VALUES ($1, 'draft_deleted', $2)",
                &[&actor, &path],
            )
            .await?;
    }
    transaction.commit().await?;
    Ok(deleted)
}

/// Every document the draft has differently from the current release, by path.
pub async fn diff(database_url: &str) -> anyhow::Result<Vec<Change>> {
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    let current = seed(&transaction).await?;
    let rows = transaction
        .query(
            "SELECT coalesce(d.path, r.path), r.content, d.content
               FROM donat_config.draft_document d
               FULL JOIN (SELECT path, content FROM donat_config.release_document WHERE release = $1) r
                 ON r.path = d.path
              WHERE d.content IS DISTINCT FROM r.content
              ORDER BY 1",
            &[&current],
        )
        .await?;
    transaction.commit().await?;
    Ok(rows
        .iter()
        .map(|row| {
            let before: Option<String> = row.get(1);
            let after: Option<String> = row.get(2);
            let kind = match (&before, &after) {
                (None, _) => ChangeKind::Added,
                (_, None) => ChangeKind::Deleted,
                _ => ChangeKind::Changed,
            };
            Change {
                path: row.get(0),
                kind,
                before,
                after,
            }
        })
        .collect())
}

/// What stops a set of documents from being stored, as the draft would
/// refuse each one: one bad document, or more than a draft keeps.
pub fn refusal_of_set(documents: &[super::Document]) -> Option<String> {
    if documents.len() as i64 > MAX_DOCUMENTS {
        return Some(format!(
            "{} documents; a configuration keeps at most {MAX_DOCUMENTS}",
            documents.len()
        ));
    }
    documents
        .iter()
        .find_map(|document| refusal(&document.path, &document.content))
}

/// Make the draft `documents` and nothing else (phase 7: a directory brought
/// in to be published), journalled under `actor` per document written or
/// deleted. Refused while a release waits, or when a document is.
pub async fn replace(
    database_url: &str,
    documents: &[super::Document],
    actor: &str,
) -> anyhow::Result<usize> {
    if documents.len() as i64 > MAX_DOCUMENTS {
        anyhow::bail!(
            "{} documents; a draft keeps at most {MAX_DOCUMENTS}",
            documents.len()
        );
    }
    for document in documents {
        if let Some(refusal) = refusal(&document.path, &document.content) {
            anyhow::bail!(refusal);
        }
    }
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    seed(&transaction).await?;
    refuse_while_queued(&transaction).await?;
    let before = draft_documents(&transaction).await?;
    let mut changed = 0;
    for old in &before {
        if !documents.iter().any(|document| document.path == old.path) {
            transaction
                .execute(
                    "DELETE FROM donat_config.draft_document WHERE path = $1",
                    &[&old.path],
                )
                .await?;
            transaction
                .execute(
                    "INSERT INTO donat_config.journal (actor, action, path) VALUES ($1, 'draft_deleted', $2)",
                    &[&actor, &old.path],
                )
                .await?;
            changed += 1;
        }
    }
    let written: Vec<(String, String)> = documents
        .iter()
        .filter(|document| !before.contains(document))
        .map(|document| (document.path.clone(), document.content.clone()))
        .collect();
    changed += written.len();
    write_in(&transaction, &written, actor).await?;
    transaction.commit().await?;
    Ok(changed)
}

/// Every document of the draft, by path.
pub async fn read_all(database_url: &str) -> anyhow::Result<BTreeMap<String, String>> {
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    seed(&transaction).await?;
    let documents = draft_documents(&transaction).await?;
    transaction.commit().await?;
    Ok(documents
        .into_iter()
        .map(|document| (document.path, document.content))
        .collect())
}

/// The channel the applier listens on for a release to decide.
pub const QUEUED_CHANNEL: &str = "donat_config_queued";

async fn queue(
    transaction: &Transaction<'_>,
    documents: &[super::Document],
    actor: &str,
) -> anyhow::Result<i64> {
    let number: i64 = transaction
        .query_one(
            "INSERT INTO donat_config.release (digest, created_by, state) VALUES ($1, $2, 'queued') RETURNING number",
            &[&super::digest(documents), &actor],
        )
        .await?
        .get(0);
    for document in documents {
        transaction
            .execute(
                "INSERT INTO donat_config.release_document (release, path, content) VALUES ($1, $2, $3)",
                &[&number, &document.path, &document.content],
            )
            .await?;
    }
    transaction
        .execute(
            "INSERT INTO donat_config.journal (actor, action, release) VALUES ($1, 'published', $2)",
            &[&actor, &number],
        )
        .await?;
    transaction
        .execute(
            "SELECT pg_notify($1, $2)",
            &[&QUEUED_CHANNEL, &number.to_string()],
        )
        .await?;
    Ok(number)
}

async fn draft_documents(transaction: &Transaction<'_>) -> anyhow::Result<Vec<super::Document>> {
    Ok(transaction
        .query(
            "SELECT path, content FROM donat_config.draft_document ORDER BY path",
            &[],
        )
        .await?
        .iter()
        .map(|row| super::Document {
            path: row.get(0),
            content: row.get(1),
        })
        .collect())
}

async fn release_documents(
    transaction: &Transaction<'_>,
    release: i64,
) -> anyhow::Result<Vec<super::Document>> {
    Ok(transaction
        .query(
            "SELECT path, content FROM donat_config.release_document WHERE release = $1 ORDER BY path",
            &[&release],
        )
        .await?
        .iter()
        .map(|row| super::Document { path: row.get(0), content: row.get(1) })
        .collect())
}

/// Queue the draft as a release for the applier, journalled under `actor`.
/// `check` sees the documents first and may refuse them with a reason, so a
/// draft that does not even load is said at once rather than by the applier.
pub async fn publish(
    database_url: &str,
    actor: &str,
    check: impl FnOnce(&[super::Document]) -> Result<(), String>,
) -> anyhow::Result<i64> {
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    let current = seed(&transaction).await?;
    refuse_while_queued(&transaction).await?;
    let documents = draft_documents(&transaction).await?;
    if documents == release_documents(&transaction, current).await? {
        anyhow::bail!(
            "the draft is the same as release {current}, which is served: there is nothing to publish"
        );
    }
    check(&documents).map_err(|refusal| anyhow!(refusal))?;
    let number = queue(&transaction, &documents, actor).await?;
    transaction.commit().await?;
    Ok(number)
}

/// Queue an earlier release again, as a new release, for the applier. Refused
/// while the draft has changes that are not published, unless
/// `discard_draft`: once the earlier release is applied, the draft is it.
pub async fn republish(
    database_url: &str,
    release: i64,
    discard_draft: bool,
    actor: &str,
) -> anyhow::Result<i64> {
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    let current = seed(&transaction).await?;
    refuse_while_queued(&transaction).await?;
    let state: Option<String> = transaction
        .query_opt(
            "SELECT state FROM donat_config.release WHERE number = $1",
            &[&release],
        )
        .await?
        .map(|row| row.get(0));
    match state.as_deref() {
        None => anyhow::bail!("there is no release {release}; config_releases lists them"),
        Some(_) if release == current => {
            anyhow::bail!("release {release} is the one served: there is nothing to publish")
        }
        Some("applied") => {}
        Some(other) => anyhow::bail!(
            "release {release} was {other}, never served: only a release that was served is published again"
        ),
    }
    if !discard_draft {
        let changed = draft_documents(&transaction).await?
            != release_documents(&transaction, current).await?;
        if changed {
            anyhow::bail!(
                "the draft has changes that are not published, and they are lost once release \
                 {release} is applied: publish them, or ask again with discard_draft"
            );
        }
    }
    let documents = release_documents(&transaction, release).await?;
    let number = queue(&transaction, &documents, actor).await?;
    transaction.commit().await?;
    Ok(number)
}

/// One release, as the configuration tools list it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Release {
    pub number: i64,
    pub state: String,
    pub current: bool,
    pub outcome: Option<String>,
    pub created_by: String,
    pub created_at: String,
    pub decided_at: Option<String>,
}

/// The latest releases, newest first.
pub async fn releases(database_url: &str, limit: i64) -> anyhow::Result<Vec<Release>> {
    let client = connect(database_url).await?;
    let rows = client
        .query(
            "SELECT r.number, r.state, r.number = c.release, r.outcome, r.created_by,
                    to_char(r.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'),
                    to_char(r.decided_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')
               FROM donat_config.release r
               LEFT JOIN donat_config.current c ON true
              ORDER BY r.number DESC
              LIMIT $1",
            &[&limit],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| Release {
            number: row.get(0),
            state: row.get(1),
            current: row.get::<_, Option<bool>>(2).unwrap_or(false),
            outcome: row.get(3),
            created_by: row.get(4),
            created_at: row.get(5),
            decided_at: row.get(6),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_is_refused_for_its_path_its_size_or_its_yaml() {
        assert_eq!(
            refusal("databases/default/tables/tables.yaml", "[]\n"),
            None
        );
        assert!(
            refusal("../etc/passwd", "a: 1")
                .unwrap()
                .contains("not a document path")
        );
        assert!(
            refusal("/version.yaml", "a: 1")
                .unwrap()
                .contains("not a document path")
        );
        assert!(
            refusal("a//b.yaml", "a: 1")
                .unwrap()
                .contains("not a document path")
        );
        assert!(
            refusal("big.yaml", &"#".repeat(MAX_DOCUMENT_BYTES + 1))
                .unwrap()
                .contains("at most 61440 bytes")
        );
        assert!(
            refusal("bad.yaml", "a: [1, 2")
                .unwrap()
                .contains("is not YAML")
        );
    }
}
