//! `donat memory list`, `donat memory forget` and `donat memory dump`.
//!
//! What an agent stores through `store_query` is kept in `donat.stored_query`
//! and served to the person whose agent stored it, and to nobody else. No
//! role reads that table and no HTTP surface manages it, so the person who
//! operates a deployment reads and removes its rows here, at deploy time,
//! with the database access every other deploy-time step already needs —
//! the family of `donat connector credentials` and `donat tenancy erase`.
//! None of these commands changes a permission, a role or the metadata.
//!
//! `list` reads. `forget` removes pairs by id, everything one person stored,
//! or what has expired — the engine's own sweep, run once, for a database no
//! engine sweeps any more. `dump` is how a pair reaches anyone but its
//! writer: it writes pairs as knowledge example files, which serve nothing
//! until a person has reviewed them, committed them and redeployed — at which
//! point each is an example like any an analyst wrote, proven for the roles
//! it names. Sharing is a pull request, never a run-time act, and there is no
//! command that writes a file back into an agent's memory.
//!
//! Review is not left to a habit. A dumped file carries the dump's marker as
//! its `source`, and the loader refuses a file that still does: the reviewer
//! reads it and puts a source of their own in its place, and that edit is
//! what lets it load. A file without the marker is a person's — written or
//! reviewed — and a dump never rewrites one.
// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::{Map as JsonMap, Value as Json};
use uuid::Uuid;

/// The longest name a question gives its file, before any suffix.
const MAX_SLUG_LEN: usize = 60;
/// The name of a file whose question has no letter and no digit in it.
const EMPTY_SLUG: &str = "query";
/// The most files one question's name is shared by: `-2` … `-999` keeps
/// every name within what a knowledge file may be called.
const MAX_SLUG_SUFFIX: usize = 999;
/// The `source` of an example a dump wrote: the marker of a file nobody has
/// reviewed, which the loader refuses until a person replaces it. Never the
/// label a stored pair is served under, which no file may claim.
const DUMPED_SOURCE: &str = donat_metadata::knowledge::DUMPED_SOURCE;

/// Which pairs a command is about. Each part narrows; none is required.
#[derive(Debug, Default, Clone)]
pub struct Filter {
    pub role: Option<String>,
    pub subject: Option<String>,
    pub tenant: Option<String>,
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

/// Connect to `source`'s database and make sure it holds the table: a
/// database the engine's migrations have not reached has no stored query,
/// and saying which command creates the table beats a missing-relation
/// error.
async fn store(database_url: &str, source: &str) -> Result<tokio_postgres::Client> {
    let client = connect(database_url).await?;
    let present: bool = client
        .query_one("select to_regclass('donat.stored_query') is not null", &[])
        .await
        .context("looking for donat.stored_query")?
        .get(0);
    if !present {
        anyhow::bail!(
            "source `{source}` has no donat.stored_query, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
        );
    }
    Ok(client)
}

/// A value as one line of a terminal: a control character is shown as its
/// escape. A question was checked when it was stored; a subject or a tenant
/// is whatever a token said.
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

/// `donat memory list`: the pairs the table holds, the most recently stored
/// first, a page at a time.
///
/// Read-only. A pair is listed whether or not it has expired — the listing
/// says when it does — and a superseded call only when asked for. What a call
/// was made with may be a person's data, so the arguments are printed only
/// with `with_arguments`.
pub async fn list(
    database_url: &str,
    source: &str,
    filter: &Filter,
    limit: i64,
    offset: i64,
    include_superseded: bool,
    with_arguments: bool,
) -> Result<()> {
    let client = store(database_url, source).await?;
    const WHICH: &str = "
  from donat.stored_query
 where ($1::text is null or role = $1::text)
   and ($2::text is null or subject = $2::text)
   and ($3::text is null or tenant = $3::text)
   and ($4::bool or superseded_at is null)";
    let total: i64 = client
        .query_one(
            &format!("select count(*){WHICH}"),
            &[
                &filter.role,
                &filter.subject,
                &filter.tenant,
                &include_superseded,
            ],
        )
        .await
        .context("counting the stored queries")?
        .get(0);
    let timestamp = |column: &str| {
        format!("to_char({column} at time zone 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')")
    };
    let rows = client
        .query(
            &format!(
                "select id, role, subject, tenant, question, tool, arguments,
                        {stored} as stored, {expires} as expires, {superseded} as superseded{WHICH}
                  order by stored_at desc, id
                  limit $5::bigint offset $6::bigint",
                stored = timestamp("stored_at"),
                expires = timestamp("expires_at"),
                superseded = timestamp("superseded_at"),
            ),
            &[
                &filter.role,
                &filter.subject,
                &filter.tenant,
                &include_superseded,
                &limit.max(0),
                &offset.max(0),
            ],
        )
        .await
        .context("reading the stored queries")?;
    if rows.is_empty() {
        println!("No pairs found.");
        return Ok(());
    }
    for row in &rows {
        println!("{}", row.get::<_, Uuid>("id"));
        println!("  role       {}", printable(row.get("role")));
        println!("  subject    {}", printable(row.get("subject")));
        let tenant: &str = row.get("tenant");
        if !tenant.is_empty() {
            println!("  tenant     {}", printable(tenant));
        }
        println!("  stored     {}", row.get::<_, &str>("stored"));
        println!("  expires    {}", row.get::<_, &str>("expires"));
        if let Some(superseded) = row.get::<_, Option<&str>>("superseded") {
            println!("  superseded {superseded}");
        }
        println!("  question   {}", printable(row.get("question")));
        println!("  tool       {}", printable(row.get("tool")));
        if with_arguments {
            // As the call sent them: compact JSON, on one line.
            println!("  arguments  {}", row.get::<_, Json>("arguments"));
        }
    }
    let first = offset.max(0) + 1;
    let last = offset.max(0) + i64::try_from(rows.len()).unwrap_or(i64::MAX);
    println!("\nShowing {first}-{last} of {total} pairs.");
    Ok(())
}

/// `donat memory forget --id`: remove the named rows, live or superseded,
/// and with a live pair the call it replaced — a forgotten pair leaves no
/// earlier version of itself behind for the next listing to find.
///
/// The count is every row removed.
pub async fn forget_ids(database_url: &str, source: &str, ids: &[Uuid]) -> Result<()> {
    let client = store(database_url, source).await?;
    let forgotten: i64 = client
        .query_one(
            "\
with named as (
    delete from donat.stored_query
     where id = any ($1::uuid[])
    returning role, subject, tenant, question, superseded_at
),
replaced as (
    delete from donat.stored_query s
     using named n
     where n.superseded_at is null
       and s.superseded_at is not null
       and s.role = n.role and s.subject = n.subject
       and s.tenant = n.tenant and s.question = n.question
       and s.id <> all ($1::uuid[])
    returning s.id
)
select (select count(*) from named) + (select count(*) from replaced)",
            &[&ids],
        )
        .await
        .context("removing the stored queries")?
        .get(0);
    println!("Forgot {forgotten} pair(s).");
    Ok(())
}

/// Where the questions agents could not answer are kept (ADR
/// api-surfaces/035), and for how many days, as the metadata says.
#[derive(Debug, Clone, PartialEq)]
pub struct UnansweredTarget {
    /// The database of `context.unanswered.source`, when it is not the one the
    /// command was pointed at; nothing when it is the same database.
    pub database_url: Option<String>,
    /// How many days a question is kept: `--unanswered-days`, else what the
    /// block declares, else the engine's default.
    pub days: u32,
}

/// The client the questions are read through, when the database holds the
/// table at all: `client` itself, or one to the database the block names.
async fn unanswered_client<'a>(
    client: &'a tokio_postgres::Client,
    target: &UnansweredTarget,
    own: &'a mut Option<tokio_postgres::Client>,
) -> Result<Option<&'a tokio_postgres::Client>> {
    let client = match &target.database_url {
        Some(url) => &*own.insert(connect(url).await?),
        None => client,
    };
    let present: bool = client
        .query_one(
            "select to_regclass('donat.unanswered_question') is not null",
            &[],
        )
        .await
        .context("looking for donat.unanswered_question")?
        .get(0);
    Ok(present.then_some(client))
}

/// `donat memory forget --subject`: remove everything one person stored, in
/// every role and every tenant, superseded calls included — the erasure of a
/// person. `confirm` has to repeat the subject.
pub async fn forget_subject(
    database_url: &str,
    source: &str,
    subject: &str,
    confirm: Option<&str>,
    unanswered: &UnansweredTarget,
) -> Result<()> {
    if confirm != Some(subject) {
        anyhow::bail!(
            "`--confirm` has to repeat the subject. A flag that is merely present is a flag \
             that gets pasted."
        );
    }
    let client = store(database_url, source).await?;
    let forgotten = client
        .execute(
            "delete from donat.stored_query where subject = $1::text",
            &[&subject],
        )
        .await
        .context("removing the stored queries")?;
    // The facts the person's agents remembered, replaced ones included, in a
    // database the facts' migration has reached.
    let facts = if client
        .query_one("select to_regclass('donat.agent_fact') is not null", &[])
        .await
        .context("looking for donat.agent_fact")?
        .get::<_, bool>(0)
    {
        client
            .execute(
                "delete from donat.agent_fact where subject = $1::text",
                &[&subject],
            )
            .await
            .context("removing the remembered facts")?
    } else {
        0
    };
    // The questions the person asked that their agents could not answer
    // (ADR api-surfaces/035), in the database the block keeps them in, where
    // the table's migration has reached it: kept under the person's name,
    // they go with the person.
    let mut own = None;
    let questions = if let Some(client) = unanswered_client(&client, unanswered, &mut own).await? {
        client
            .execute(
                "delete from donat.unanswered_question where subject = $1::text",
                &[&subject],
            )
            .await
            .context("removing the unanswered questions")?
    } else {
        0
    };
    // The chats the person bound for notifications (spec 023), where the
    // tables' migration has reached this database: an address goes with the
    // person.
    let notifications = crate::notifications_cli::forget_on(&client, subject).await?;
    println!("Forgot {forgotten} pair(s).");
    println!("Forgot {facts} fact(s).");
    println!("Forgot {questions} unanswered question(s).");
    if let Some(notifications) = notifications {
        println!("Forgot {} notification binding(s).", notifications.bindings);
    }
    Ok(())
}

/// `donat memory forget --expired`: remove what has expired, and the
/// superseded calls nothing can serve — exactly what the engine's sweep
/// removes, once, now.
///
/// For a database no engine sweeps: a deployment that used to let a role
/// store and no longer declares it runs no sweep, and the questions stored
/// there would stay past their expiry for good. Nothing live is touched.
///
/// The questions agents could not answer are removed too once they are older
/// than the days `unanswered` says: a deployment that no longer declares
/// `context.unanswered` runs no sweep for them either.
pub async fn forget_expired(
    database_url: &str,
    source: &str,
    unanswered: &UnansweredTarget,
) -> Result<()> {
    let client = store(database_url, source).await?;
    let forgotten = crate::mcp::remove_expired_stored_queries(&client, || false)
        .await
        .context("removing the expired stored queries")?;
    let facts = crate::mcp::remove_expired_facts(&client, || false)
        .await
        .context("removing the expired facts")?;
    let mut own = None;
    let days = i32::try_from(unanswered.days).unwrap_or(i32::MAX);
    let questions = match unanswered_client(&client, unanswered, &mut own).await? {
        Some(client) => crate::mcp::remove_expired_unanswered(client, days, || false)
            .await
            .context("removing the expired unanswered questions")?,
        None => 0,
    };
    println!("Forgot {forgotten} pair(s).");
    println!("Forgot {facts} fact(s).");
    println!(
        "Forgot {questions} unanswered question(s) older than {} day(s).",
        unanswered.days
    );
    Ok(())
}

/// One example a dump writes: a question, the call that answers it, and the
/// roles whose agents stored exactly that call for it.
#[derive(Debug, Clone, PartialEq)]
struct Dumped {
    question: String,
    tool: String,
    arguments: JsonMap<String, Json>,
    roles: Vec<String>,
    tags: Vec<String>,
    /// How many different calls the dumped pairs held for this question.
    calls: usize,
}

/// The examples a run of pairs becomes, given oldest first.
///
/// One question is one example. Where several people or roles stored the same
/// call for it, the example names every such role and carries every tag; where
/// they stored different calls, the one stored last is the example — as it is
/// the one a store keeps live — and the count of calls says a reviewer has
/// something to decide.
fn examples_of(pairs: impl IntoIterator<Item = Dumped>) -> Vec<Dumped> {
    let mut examples: Vec<Dumped> = Vec::new();
    for pair in pairs {
        let Some(example) = examples
            .iter_mut()
            .find(|example| example.question == pair.question)
        else {
            examples.push(pair);
            continue;
        };
        if example.tool == pair.tool && example.arguments == pair.arguments {
            for role in pair.roles {
                if !example.roles.contains(&role) {
                    example.roles.push(role);
                }
            }
            for tag in pair.tags {
                if !example.tags.contains(&tag) {
                    example.tags.push(tag);
                }
            }
        } else {
            let calls = example.calls + 1;
            *example = Dumped { calls, ..pair };
        }
    }
    examples
}

/// `donat memory dump`: write the live, unexpired pairs the filter admits as
/// knowledge example files under `out`, oldest first.
///
/// The files name the role and nothing about the person or the tenant.
/// Nothing here is served to anyone until a person commits it and the
/// deployment is redeployed.
pub async fn dump(database_url: &str, source: &str, filter: &Filter, out: &Path) -> Result<()> {
    let client = store(database_url, source).await?;
    let rows = client
        .query(
            "\
select role, question, tool, arguments, tags
  from donat.stored_query
 where ($1::text is null or role = $1::text)
   and ($2::text is null or subject = $2::text)
   and ($3::text is null or tenant = $3::text)
   and superseded_at is null and expires_at > now()
 order by stored_at, id",
            &[&filter.role, &filter.subject, &filter.tenant],
        )
        .await
        .context("reading the stored queries")?;
    if rows.is_empty() {
        println!("No pairs to dump.");
        return Ok(());
    }
    let pairs = rows.len();
    let examples = examples_of(rows.into_iter().filter_map(|row| {
        let Json::Object(arguments) = row.get::<_, Json>("arguments") else {
            return None;
        };
        Some(Dumped {
            question: row.get("question"),
            tool: row.get("tool"),
            arguments,
            roles: vec![row.get("role")],
            tags: row.get("tags"),
            calls: 1,
        })
    }));
    std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    for example in &examples {
        let question = printable(&example.question);
        match write_example_file(out, example)? {
            Written::New(_) | Written::Rewritten(_) => {}
            Written::Beside { path, existing } => println!(
                "`{question}` is already asked by {}, which a person wrote or reviewed; the stored call is written beside it as {}",
                file_name(&existing),
                file_name(&path)
            ),
            Written::AlreadyAnExample(existing) => println!(
                "`{question}` is already an example with the same call in {}; nothing is written for it",
                file_name(&existing)
            ),
        }
        if example.calls > 1 {
            println!(
                "`{}` was stored with {} different calls; the most recently stored is written",
                printable(&example.question),
                example.calls
            );
        }
    }
    println!("Dumped {pairs} pair(s) to {}", out.display());
    Ok(())
}

/// The name a question gives its file: lower-cased, every run of characters
/// outside `a`–`z` and `0`–`9` a single `-`, no `-` at either end, at most
/// sixty characters and no `-` where it was cut. A question with no letter
/// and no digit is `query`.
fn slugify(text: &str) -> String {
    let mut slug = String::new();
    for ch in text.trim().to_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            slug.push(ch);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let mut slug = slug.trim_matches('-').to_string();
    if slug.len() > MAX_SLUG_LEN {
        // Every character is ASCII, so a byte is a character.
        slug.truncate(MAX_SLUG_LEN);
        slug.truncate(slug.trim_end_matches('-').len());
    }
    if slug.is_empty() {
        EMPTY_SLUG.to_string()
    } else {
        slug
    }
}

/// A path's last component, for a line of output.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Where a question's example goes under `dir`.
#[derive(Debug, PartialEq)]
enum Place {
    /// A name no file has.
    New(PathBuf),
    /// A file an earlier dump wrote for this question and nobody has reviewed
    /// since: rewritten where it is, keeping the notes below its front matter.
    Rewrite { path: PathBuf, notes: String },
    /// A file a person wrote or reviewed already asks the question with
    /// another call: it is left as it is, and the stored call goes to `path`.
    Beside { path: PathBuf, existing: PathBuf },
    /// A file a person wrote or reviewed already pairs the question with
    /// this very call. There is nothing to add.
    AlreadyAnExample(PathBuf),
}

/// Where `example` goes under `dir`: the first of `<name>.md`, `<name>-2.md`,
/// `<name>-3.md`, … that is free, or that an earlier dump wrote for the same
/// question.
///
/// Only a file that still carries the dump's marker is the dump's to rewrite.
/// Every other file is a person's — an analyst's example, or a dumped one a
/// reviewer has made their own — whatever it asks: a file that asks another
/// question keeps its name, and so does one that asks this question, with
/// its call, its roles and its notes.
fn place(example: &Dumped, dir: &Path) -> Result<Place> {
    let base = slugify(&example.question);
    let mut candidate = base.clone();
    let mut asked_by: Option<PathBuf> = None;
    for n in 2..=MAX_SLUG_SUFFIX + 1 {
        let path = dir.join(format!("{candidate}.md"));
        if !path.exists() {
            return Ok(match asked_by {
                Some(existing) => Place::Beside { path, existing },
                None => Place::New(path),
            });
        }
        let existing = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| donat_metadata::knowledge::example_on_disk(&text))
            .filter(|file| file.question == example.question);
        if let Some(file) = existing {
            if file.is_unreviewed_dump() {
                return Ok(Place::Rewrite {
                    path,
                    notes: file.notes,
                });
            }
            if file.tool.as_deref() == Some(example.tool.as_str())
                && file.arguments.as_ref() == Some(&example.arguments)
            {
                return Ok(Place::AlreadyAnExample(path));
            }
            asked_by.get_or_insert(path);
        }
        candidate = format!("{base}-{n}");
    }
    anyhow::bail!(
        "{} already holds {MAX_SLUG_SUFFIX} files named `{base}` that are not this question's to rewrite",
        dir.display()
    )
}

/// The front matter of an example file, in the order an analyst writes it.
#[derive(Serialize)]
struct ExampleFrontMatter<'a> {
    question: &'a str,
    tool: &'a str,
    arguments: &'a JsonMap<String, Json>,
    roles: &'a [String],
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    tags: &'a [String],
    source: &'a str,
}

/// An example file's text: its front matter, and below it the notes the file
/// already had, kept as they were.
fn render_example_file(example: &Dumped, notes: Option<&str>) -> Result<String> {
    let front = serde_yaml::to_string(&ExampleFrontMatter {
        question: &example.question,
        tool: &example.tool,
        arguments: &example.arguments,
        roles: &example.roles,
        tags: &example.tags,
        source: DUMPED_SOURCE,
    })
    .context("rendering an example's front matter")?;
    let mut text = format!("---\n{front}---\n");
    if let Some(notes) = notes.map(str::trim).filter(|notes| !notes.is_empty()) {
        text.push_str(&format!("\n{notes}\n"));
    }
    Ok(text)
}

/// What became of one example of a dump.
#[derive(Debug, PartialEq)]
enum Written {
    New(PathBuf),
    Rewritten(PathBuf),
    Beside { path: PathBuf, existing: PathBuf },
    AlreadyAnExample(PathBuf),
}

/// Write one example under `dir` and say what became of it: the same
/// question goes to the file an earlier dump wrote for it, and a file a
/// person wrote or reviewed is never written to.
fn write_example_file(dir: &Path, example: &Dumped) -> Result<Written> {
    let (path, notes, written) = match place(example, dir)? {
        Place::AlreadyAnExample(existing) => return Ok(Written::AlreadyAnExample(existing)),
        Place::New(path) => (path.clone(), None, Written::New(path)),
        Place::Rewrite { path, notes } => (path.clone(), Some(notes), Written::Rewritten(path)),
        Place::Beside { path, existing } => {
            (path.clone(), None, Written::Beside { path, existing })
        }
    };
    std::fs::write(&path, render_example_file(example, notes.as_deref())?)
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(written)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn pair(question: &str, role: &str, arguments: Json, tags: &[&str]) -> Dumped {
        Dumped {
            question: question.to_string(),
            tool: "inventory_lookup".to_string(),
            arguments: arguments.as_object().expect("an object").clone(),
            roles: vec![role.to_string()],
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            calls: 1,
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("donat_memory_cli_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create a scratch directory");
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("read the directory")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn slug_matches_the_reference_rule() {
        assert_eq!(
            slugify("What is the total revenue across all orders?"),
            "what-is-the-total-revenue-across-all-orders"
        );
        // Nothing to name it by.
        assert_eq!(slugify("???"), "query");
        assert_eq!(slugify(""), "query");
        assert_eq!(slugify("  \t "), "query");
        // A run of anything else is one separator, and none at either end.
        assert_eq!(slugify("  Sold -- pets?!  (2026) "), "sold-pets-2026");
        assert_eq!(slugify("pets_lookup v2"), "pets-lookup-v2");
        // A letter outside a-z separates: nothing is folded.
        assert_eq!(slugify("Café au lait"), "caf-au-lait");
        assert_eq!(slugify("Сколько pets?"), "pets");
        // Seventy-one characters are cut at sixty, in the middle of a word;
        // a cut that lands on a separator does not leave it at the end.
        let long = "one two three four five six seven eight nine ten eleven twelve thirteen";
        assert_eq!(long.len(), 71);
        let slug = slugify(long);
        assert_eq!(
            slug,
            "one-two-three-four-five-six-seven-eight-nine-ten-eleven-twel"
        );
        assert_eq!(slug.len(), 60);
        let cut_on_a_separator = format!("{} tail", "a".repeat(59));
        assert_eq!(slugify(&cut_on_a_separator), "a".repeat(59));
        // Exactly sixty is not cut.
        assert_eq!(slugify(&"b".repeat(60)), "b".repeat(60));
        // The longest name with the longest suffix is still a knowledge id.
        assert!(format!("{}-{MAX_SLUG_SUFFIX}", "b".repeat(MAX_SLUG_LEN)).len() <= 64);
    }

    #[test]
    fn an_example_file_is_what_an_analyst_would_have_written() {
        let example = pair(
            "Which pets have we sold?",
            "staff",
            json!({ "where": { "status": { "_eq": "sold" } } }),
            &["sales"],
        );
        let text = render_example_file(&example, None).expect("renders");
        assert_eq!(
            text,
            "\
---
question: Which pets have we sold?
tool: inventory_lookup
arguments:
  where:
    status:
      _eq: sold
roles:
- staff
tags:
- sales
source: stored query
---
"
        );
        // The loader's own split reads back the question that was written,
        // and that the file is a dump nobody has reviewed.
        let on_disk = |text: &str| {
            let file = donat_metadata::knowledge::example_on_disk(text).expect("an example");
            (
                file.question.clone(),
                file.notes.clone(),
                file.is_unreviewed_dump(),
            )
        };
        assert_eq!(
            on_disk(&text),
            ("Which pets have we sold?".to_string(), String::new(), true)
        );
        // No tags, no `tags:`; a question YAML would misread is quoted.
        let awkward = pair("yes: or #no?", "staff", json!({}), &[]);
        let text = render_example_file(&awkward, Some("  Checked.\n\n")).expect("renders");
        assert!(!text.contains("tags"), "{text}");
        assert!(text.ends_with("---\n\nChecked.\n"), "{text}");
        assert_eq!(
            on_disk(&text),
            ("yes: or #no?".to_string(), "Checked.".to_string(), true)
        );
        // The label a stored pair is served under is never written to a file.
        assert_ne!(DUMPED_SOURCE, donat_metadata::knowledge::AGENT_SOURCE);
    }

    #[test]
    fn same_question_rewrites_the_file_and_keeps_its_body() {
        let dir = scratch("rewrite");
        let first = pair(
            "Which pets have we sold?",
            "staff",
            json!({ "where": { "status": { "_eq": "sold" } } }),
            &[],
        );
        let path = dir.join("which-pets-have-we-sold.md");
        assert_eq!(
            write_example_file(&dir, &first).expect("writes"),
            Written::New(path.clone())
        );

        // A person adds notes below the front matter.
        let written = std::fs::read_to_string(&path).expect("read");
        std::fs::write(&path, format!("{written}\nCount refunds as sold.\n")).expect("annotate");

        // The same question again, with another call: the same file, the new
        // call, the notes kept.
        let second = pair(
            "Which pets have we sold?",
            "staff",
            json!({ "limit": 5 }),
            &[],
        );
        assert_eq!(
            write_example_file(&dir, &second).expect("writes"),
            Written::Rewritten(path.clone())
        );
        assert_eq!(names(&dir), ["which-pets-have-we-sold.md"]);
        let rewritten = std::fs::read_to_string(&path).expect("read");
        assert!(rewritten.contains("limit: 5"), "{rewritten}");
        assert!(!rewritten.contains("_eq"), "{rewritten}");
        assert!(
            rewritten.ends_with("---\n\nCount refunds as sold.\n"),
            "{rewritten}"
        );
        // Written twice more, it does not grow.
        write_example_file(&dir, &second).expect("writes");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), rewritten);
    }

    #[test]
    fn a_file_a_person_wrote_is_never_rewritten() {
        let dir = scratch("hand_written");
        let question = "Which pets have we sold?";
        // An analyst's example for the question, in the file a dump would
        // name: its own call, two roles, notes.
        let analysts = "---\nquestion: Which pets have we sold?\ntool: inventory_lookup\narguments:\n  where: { status: { _eq: sold } }\nroles: [customer, staff]\n---\nCount refunds as sold.\n";
        let path = dir.join("which-pets-have-we-sold.md");
        std::fs::write(&path, analysts).expect("write the analyst's file");

        // A staff agent stored another call for it. The dump leaves the
        // analyst's file as it is, byte for byte, and writes beside it.
        let stored = pair(question, "staff", json!({ "limit": 5 }), &[]);
        let beside = dir.join("which-pets-have-we-sold-2.md");
        assert_eq!(
            write_example_file(&dir, &stored).expect("writes"),
            Written::Beside {
                path: beside.clone(),
                existing: path.clone()
            }
        );
        assert_eq!(std::fs::read_to_string(&path).expect("read"), analysts);
        let dumped = std::fs::read_to_string(&beside).expect("read");
        assert!(
            dumped.contains("limit: 5") && dumped.contains("source: stored query"),
            "{dumped}"
        );
        assert!(!dumped.contains("Count refunds"), "{dumped}");
        // Dumped again, the file the dump wrote is the one rewritten.
        let newer = pair(question, "staff", json!({ "limit": 6 }), &[]);
        assert_eq!(
            write_example_file(&dir, &newer).expect("writes"),
            Written::Rewritten(beside.clone())
        );
        assert_eq!(std::fs::read_to_string(&path).expect("read"), analysts);
        assert_eq!(
            names(&dir),
            ["which-pets-have-we-sold-2.md", "which-pets-have-we-sold.md"]
        );

        // Reviewed — the marker replaced by the reviewer's own source — the
        // dumped file is a person's too, and is not rewritten either.
        let reviewed = std::fs::read_to_string(&beside)
            .expect("read")
            .replace("source: stored query", "source: reviewed");
        std::fs::write(&beside, &reviewed).expect("review the file");
        let newest = pair(question, "staff", json!({ "limit": 7 }), &[]);
        assert_eq!(
            write_example_file(&dir, &newest).expect("writes"),
            Written::Beside {
                path: dir.join("which-pets-have-we-sold-3.md"),
                existing: path.clone()
            }
        );
        assert_eq!(std::fs::read_to_string(&beside).expect("read"), reviewed);

        // A call a person already stands behind adds nothing: the analyst's
        // own, or the reviewed one, whoever stored it and under which role.
        let files = names(&dir);
        for known in [
            json!({ "where": { "status": { "_eq": "sold" } } }),
            json!({ "limit": 6 }),
        ] {
            let again = pair(question, "manager", known, &["sales"]);
            assert!(
                matches!(
                    write_example_file(&dir, &again).expect("nothing to write"),
                    Written::AlreadyAnExample(_)
                ),
                "{again:?}"
            );
        }
        assert_eq!(names(&dir), files);
        assert_eq!(std::fs::read_to_string(&path).expect("read"), analysts);
    }

    #[test]
    fn colliding_slug_takes_a_numeric_suffix() {
        let dir = scratch("collide");
        let asked = |question: &str| pair(question, "staff", json!({}), &[]);
        let written =
            |question: &str| match write_example_file(&dir, &asked(question)).expect("writes") {
                Written::New(path) | Written::Rewritten(path) => path,
                other => panic!("{question}: {other:?}"),
            };
        // Three questions, one name.
        let first = written("Sold pets?");
        let second = written("sold, pets!");
        let third = written("SOLD PETS");
        assert_eq!(first, dir.join("sold-pets.md"));
        assert_eq!(second, dir.join("sold-pets-2.md"));
        assert_eq!(third, dir.join("sold-pets-3.md"));
        // Each finds its own file again, whatever order they come in.
        assert_eq!(written("SOLD PETS"), third);
        assert_eq!(written("Sold pets?"), first);
        assert_eq!(
            names(&dir),
            ["sold-pets-2.md", "sold-pets-3.md", "sold-pets.md"]
        );
        // A file of that name that is no example is left alone.
        std::fs::write(dir.join("readme.md"), "Notes, with no front matter.\n").expect("write");
        let beside = written("Readme");
        assert_eq!(beside, dir.join("readme-2.md"));
        assert_eq!(
            std::fs::read_to_string(dir.join("readme.md")).expect("read"),
            "Notes, with no front matter.\n"
        );
    }

    #[test]
    fn one_question_is_one_example_naming_every_role_that_stored_the_call() {
        let sold = json!({ "where": { "status": { "_eq": "sold" } } });
        let examples = examples_of([
            pair(
                "Which pets have we sold?",
                "staff",
                sold.clone(),
                &["sales"],
            ),
            pair("Which pets are new?", "staff", json!({}), &[]),
            // The same call from another role, and from the first again.
            pair(
                "Which pets have we sold?",
                "manager",
                sold.clone(),
                &["weekly", "sales"],
            ),
            pair("Which pets have we sold?", "staff", sold.clone(), &[]),
        ]);
        assert_eq!(examples.len(), 2);
        assert_eq!(examples[0].question, "Which pets have we sold?");
        assert_eq!(examples[0].roles, ["staff", "manager"]);
        assert_eq!(examples[0].tags, ["sales", "weekly"]);
        assert_eq!(examples[0].calls, 1);
        assert_eq!(examples[1].question, "Which pets are new?");

        // Another call for the question: the one stored last is the example,
        // for the role that stored it, and the count says there were two.
        let examples = examples_of([
            pair(
                "Which pets have we sold?",
                "staff",
                sold.clone(),
                &["sales"],
            ),
            pair(
                "Which pets have we sold?",
                "manager",
                json!({ "limit": 5 }),
                &[],
            ),
        ]);
        assert_eq!(examples.len(), 1);
        assert_eq!(examples[0].roles, ["manager"]);
        assert_eq!(
            examples[0].arguments,
            *json!({ "limit": 5 }).as_object().expect("object")
        );
        assert!(examples[0].tags.is_empty());
        assert_eq!(examples[0].calls, 2);
    }

    #[test]
    fn a_control_character_is_printed_as_its_escape() {
        assert_eq!(printable("alice"), "alice");
        assert_eq!(printable("al\u{1b}[2Jice\n"), "al\\u{1b}[2Jice\\n");
        assert_eq!(printable("Zoë — café"), "Zoë — café");
    }
}
