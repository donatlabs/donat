//! Conformance for what an agent stores: `context.store_query` in `mcp.yaml`,
//! the engine table behind it, and the `store_query` tool.
//!
//! These are Donat-owned cases, in two halves. The first is deploy time: each
//! case is a small metadata directory and the sentence `donat validate` — or
//! the engine at boot — refuses it with. A deployment either says which roles'
//! agents remember in a way the engine can keep, or it does not start.
//!
//! The second is the tool itself, called over `/mcp` as a role and a person.
//! The fixtures under `fixtures/mcp/stored_queries/` hold the exact structured
//! results; the tests here hold what a fixture cannot — the harness drops
//! `result.content` before it compares, so every refusal's message is asserted
//! in Rust — and what only the table can say: that a refusal wrote nothing,
//! that the same question is one row, that the call it replaces is kept once.
//!
//! The third half is the read: `recall_queries` and `list_stored_queries`
//! over what an analyst wrote and what the caller's own agent stored. The
//! table is seeded with rows that must not be served — expired, superseded,
//! no longer provable, another person's, another role's — beside the ones
//! that must, so each fixture pins an absence as exactly as a presence.
//!
//! Last is what happens to a pair without its writer: the sweep that removes
//! what expired, the operator's `donat memory list | forget | dump`, and the
//! tenant commands that erase and export a tenant's pairs with its rows.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use donat_conformance::{
    FixtureColumn, FixtureColumnType, Running, Suite, TableFixture, Transport,
    VALIDATE_SESSION_ENV, engine_binary, fixture_root, pg_admin_url,
};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};

/// `user` reads everything, `viewer` reads a pet's id and name.
const TABLES: &str = "
CREATE TABLE category (
  id INT PRIMARY KEY,
  name TEXT NOT NULL
);
CREATE TABLE pet (
  id INT PRIMARY KEY,
  name TEXT NOT NULL,
  status TEXT NOT NULL,
  category_id INT REFERENCES category (id)
);
";

const DATABASES: &str = "\
- name: default
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: DONAT_DATABASE_URL
  tables:
    - table: { schema: public, name: category }
      select_permissions:
        - role: user
          permission: { columns: '*', filter: {} }
    - table: { schema: public, name: pet }
      object_relationships:
        - name: category
          using:
            foreign_key_constraint_on: category_id
      select_permissions:
        - role: user
          permission: { columns: '*', filter: {} }
        - role: viewer
          permission: { columns: [id, name], filter: {} }
";

const QUERY_COLLECTIONS: &str = "\
- name: agent
  definition:
    queries:
      - name: AvailablePets
        query: |
          query ($limit: Int) {
            pet(order_by: {id: asc}, limit: $limit) { id name }
          }
";

/// `pets_available` for both roles, `pets_lookup` for `user`,
/// `pets_lookup_viewer` for `viewer`. Both roles get the context tools; only
/// `user` may store.
const MCP: &str = "\
tools:
  - name: pets_available
    description: List available pets by id.
    source: { saved_query: { collection: agent, query: AvailablePets } }
    permissions: [user, viewer]
    arguments: { limit: Maximum number of pets. }
table_tools:
  - table: { schema: public, name: pet }
    operations:
      - { operation: query, name: pets_lookup, description: Search pets with a filter., permissions: [user] }
      - { operation: query, name: pets_lookup_viewer, description: Search pets by name., permissions: [viewer] }
context:
  permissions: [user, viewer]
  store_query:
    permissions: [user]
";

const SOLD_PETS: &str = "\
---
question: Which pets have we sold?
tool: pets_lookup
arguments:
  where: { status: { _eq: sold } }
roles: [user]
---
";

fn with_db(admin_url: &str, db: &str) -> String {
    let (prefix, _) = admin_url.rsplit_once('/').expect("PG_URL has a db path");
    format!("{prefix}/{db}")
}

/// The engine's own migrations, as the image ships them.
fn engine_migrations() -> PathBuf {
    fixture_root().join("../../../migrations")
}

/// Every engine migration but the one that creates `donat.stored_query`: a
/// database that was migrated before the table existed.
fn migrations_before_stored_queries() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!(
            "donat_migrations_before_stored_queries_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the migrations directory");
        let mut left_out = 0;
        for entry in std::fs::read_dir(engine_migrations()).expect("read the engine's migrations") {
            let path = entry.expect("a migration file").path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .expect("a migration has a name")
                .to_string();
            if name.ends_with("__donat_stored_query.sql") {
                left_out += 1;
                continue;
            }
            std::fs::copy(&path, dir.join(name)).expect("copy a migration");
        }
        assert_eq!(left_out, 1, "one migration creates donat.stored_query");
        dir
    })
}

fn migrate(db: &str, migrations: &Path) {
    let output = Command::new(engine_binary())
        .arg("migrate")
        .arg("--migrations-dir")
        .arg(migrations)
        .env("DONAT_DATABASE_URL", db)
        .output()
        .expect("run donat migrate");
    assert!(
        output.status.success(),
        "donat migrate failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A fresh database holding the two tables, migrated with `migrations` when
/// there are any.
fn fresh_db(name: &str, migrations: Option<&Path>) -> String {
    let admin = pg_admin_url();
    let mut client = postgres::Client::connect(&admin, postgres::NoTls)
        .expect("connect to PG_URL (is postgres up?)");
    client
        .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
        .expect("drop the stored-query test database");
    client
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .expect("create the stored-query test database");
    let url = with_db(&admin, name);
    postgres::Client::connect(&url, postgres::NoTls)
        .expect("connect to the stored-query test database")
        .batch_execute(TABLES)
        .expect("create the tables");
    if let Some(migrations) = migrations {
        migrate(&url, migrations);
    }
    url
}

/// `validate` only reads, so every validate case shares one migrated database.
fn validate_db() -> &'static str {
    static DB: OnceLock<String> = OnceLock::new();
    DB.get_or_init(|| {
        fresh_db(
            "conf_mcp_stored_queries_validate",
            Some(&engine_migrations()),
        )
    })
}

/// The deployment every deploy-time case starts from, with `files` written
/// over it.
fn metadata_dir(files: &[(&str, &str)]) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "dist_mcp_stored_queries_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let base = [
        ("version.yaml", "version: 3\n"),
        ("databases/databases.yaml", DATABASES),
        ("query_collections.yaml", QUERY_COLLECTIONS),
        ("mcp.yaml", MCP),
        ("knowledge/examples/sold-pets.md", SOLD_PETS),
    ];
    for (rel, content) in base.iter().chain(files) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("create metadata directory");
        std::fs::write(path, content).expect("write metadata file");
    }
    dir
}

fn validate_against(metadata_dir: &Path, db: &str) -> (bool, String) {
    let output = Command::new(engine_binary())
        .args(["validate", "--metadata-dir"])
        .arg(metadata_dir)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .env("DONAT_DATABASE_URL", db)
        .output()
        .expect("run donat validate");
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), combined)
}

/// `donat validate` exits non-zero on the deployment with `files` written over
/// it, and says `expected`.
#[track_caller]
fn assert_refused(files: &[(&str, &str)], expected: &str) {
    let dir = metadata_dir(files);
    let (ok, output) = validate_against(&dir, validate_db());
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    assert!(
        output.contains(expected),
        "validate must say:\n{expected}\nbut said:\n{output}"
    );
}

#[test]
fn validate_accepts_a_store_query_declaration() {
    let dir = metadata_dir(&[]);
    let (ok, output) = validate_against(&dir, validate_db());
    assert!(ok, "the deployment must validate:\n{output}");
}

#[test]
fn validate_refuses_a_store_role_outside_context() {
    // `viewer` is left out of the context, and may still store: it would keep
    // pairs no tool ever hands back to it.
    assert_refused(
        &[(
            "mcp.yaml",
            &MCP.replace(
                "context:\n  permissions: [user, viewer]\n  store_query:\n    permissions: [user]\n",
                "context:\n  permissions: [user]\n  store_query:\n    permissions: [user, viewer]\n",
            ),
        )],
        "mcp.yaml: context.store_query role `viewer` is not in context.permissions, so it could store queries it could never recall",
    );
    // A role nothing grants anything to is said first.
    assert_refused(
        &[(
            "mcp.yaml",
            &MCP.replace(
                "    permissions: [user]\n",
                "    permissions: [user, usr]\n",
            ),
        )],
        "mcp.yaml: context.store_query role `usr` holds no permission anywhere in this deployment",
    );
    assert_refused(
        &[(
            "mcp.yaml",
            &MCP.replace("    permissions: [user]\n", "    permissions: []\n"),
        )],
        "mcp.yaml: context.store_query must declare at least one role",
    );
    assert_refused(
        &[(
            "mcp.yaml",
            &MCP.replace(
                "    permissions: [user]\n",
                "    permissions: [user]\n    subject: user_id\n",
            ),
        )],
        "mcp.yaml: context.store_query.subject `user_id` must be a session variable (X-Donat-…)",
    );
}

#[test]
fn validate_refuses_a_store_source_that_is_not_postgres() {
    let stored_in = |source: &str| {
        MCP.replace(
            "    permissions: [user]\n",
            &format!("    permissions: [user]\n    source: {source}\n"),
        )
    };
    let with_archive = format!(
        "{DATABASES}- name: archive\n  kind: sqlite\n  configuration:\n    connection_info:\n      database_url: ':memory:'\n  tables: []\n"
    );
    assert_refused(
        &[
            ("databases/databases.yaml", &with_archive),
            ("mcp.yaml", &stored_in("archive")),
        ],
        "mcp.yaml: context.store_query.source `archive` is not a Postgres source; stored queries are kept in Postgres",
    );
    assert_refused(
        &[("mcp.yaml", &stored_in("warehouse"))],
        "mcp.yaml: context.store_query.source `warehouse` is not a source of this deployment",
    );
}

#[test]
fn validate_refuses_an_example_claiming_the_agent_source() {
    let file = "knowledge/examples/sold-pets.md";
    let dir = metadata_dir(&[(
        file,
        &SOLD_PETS.replace("roles: [user]\n", "roles: [user]\nsource: agent\n"),
    )]);
    let (ok, output) = validate_against(&dir, validate_db());
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let expected = format!(
        "invalid knowledge file {}: source `agent` is reserved for queries an agent stored",
        dir.join(file).display()
    );
    assert!(output.contains(&expected), "{expected}\n---\n{output}");
}

#[test]
fn validate_refuses_a_published_tool_named_store_query() {
    assert_refused(
        &[(
            "mcp.yaml",
            &MCP.replace("name: pets_lookup_viewer", "name: store_query"),
        )],
        "mcp.yaml: tool name `store_query` is reserved for the engine's context tools",
    );
    // The name is the engine's whether or not this deployment lets anyone
    // store yet.
    let (published, _) = MCP
        .split_once("context:")
        .expect("mcp.yaml has a context section");
    let dir = metadata_dir(&[(
        "mcp.yaml",
        &published.replace("name: pets_available", "name: store_query"),
    )]);
    std::fs::remove_dir_all(dir.join("knowledge")).expect("remove the knowledge");
    let (ok, output) = validate_against(&dir, validate_db());
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let expected = "mcp.yaml: tool name `store_query` is reserved for the engine's context tools";
    assert!(output.contains(expected), "{expected}\n---\n{output}");
    // And a worked example may not teach an agent to call it.
    let file = "knowledge/examples/sold-pets.md";
    let dir = metadata_dir(&[(file, &SOLD_PETS.replace("pets_lookup", "store_query"))]);
    let (ok, output) = validate_against(&dir, validate_db());
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let expected = format!(
        "invalid knowledge file {}: tool `store_query` is one of the engine's context tools; name a published business tool",
        dir.join(file).display()
    );
    assert!(output.contains(&expected), "{expected}\n---\n{output}");
}

/// What the engine says of a deployment that may store and has nowhere to.
const NEEDS_THE_TABLE: &str = "context.store_query needs donat.stored_query in source `default`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations";

#[test]
fn validate_refuses_store_query_without_engine_migrations() {
    // Every engine migration but the one that creates the table.
    let db = fresh_db(
        "conf_mcp_stored_queries_unmigrated",
        Some(migrations_before_stored_queries()),
    );
    let dir = metadata_dir(&[]);
    let (ok, output) = validate_against(&dir, &db);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    assert!(
        output.contains(NEEDS_THE_TABLE),
        "{NEEDS_THE_TABLE}\n---\n{output}"
    );

    // Without the block the same database is enough.
    let dir = metadata_dir(&[(
        "mcp.yaml",
        &MCP.replace("  store_query:\n    permissions: [user]\n", ""),
    )]);
    let (ok, output) = validate_against(&dir, &db);
    assert!(ok, "the deployment must validate:\n{output}");
}

/// A port nothing is listening on at the moment it is returned.
fn unused_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind an ephemeral port")
        .local_addr()
        .expect("read the bound address")
        .port()
}

/// Start the engine on `dir` against `db` with every request running as
/// `unauthorized_role`, wait for it to give up, and return what it said.
#[track_caller]
fn refused_boot(dir: &Path, db: &str, unauthorized_role: &str) -> String {
    let log_path = dir.join("engine.log");
    let log = std::fs::File::create(&log_path).expect("create the engine log");
    let mut child = Command::new(engine_binary())
        .arg("--port")
        .arg(unused_port().to_string())
        .arg("--metadata-dir")
        .arg(dir)
        .env("DONAT_DATABASE_URL", db)
        .env("DONAT_GRAPHQL_DATABASE_URL", db)
        // A boot that can resolve no session refuses before it reads
        // `mcp.yaml`; one explicit role for every request satisfies it.
        .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", unauthorized_role)
        .stdout(Stdio::from(log.try_clone().expect("share the engine log")))
        .stderr(Stdio::from(log))
        .spawn()
        .expect("start donat");

    // The exit is the event waited on; the deadline only bounds an engine
    // that came up and is serving what it should have refused.
    let pid = child.id();
    let (sent, exited) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(child.wait());
    });
    let status = match exited.recv_timeout(Duration::from_secs(120)) {
        Ok(status) => status.expect("wait for the engine process"),
        Err(_) => {
            let _ = Command::new("kill").arg(pid.to_string()).status();
            panic!(
                "the engine is still running on a deployment it must refuse:\n{}",
                std::fs::read_to_string(&log_path).unwrap_or_default()
            );
        }
    };
    let output = std::fs::read_to_string(&log_path).expect("read the engine log");
    assert!(!status.success(), "the engine exited cleanly:\n{output}");
    output
}

#[test]
fn engine_refuses_to_boot_store_query_without_engine_migrations() {
    let db = fresh_db(
        "conf_mcp_stored_queries_boot",
        Some(migrations_before_stored_queries()),
    );
    let dir = metadata_dir(&[]);
    let output = refused_boot(&dir, &db, "anonymous");
    assert!(
        output.contains(NEEDS_THE_TABLE),
        "{NEEDS_THE_TABLE}\n---\n{output}"
    );
}

#[test]
fn engine_refuses_to_publish_store_query_to_the_unauthorized_role() {
    let db = fresh_db("conf_mcp_stored_queries_public", Some(&engine_migrations()));
    // Every unauthenticated request of this deployment runs as `user`, and
    // `user` may store: whose would the pairs be?
    let dir = metadata_dir(&[]);
    let output = refused_boot(&dir, &db, "user");
    let expected = "context.store_query is published to `user`, the role an unauthenticated request runs as; a stored query belongs to a person";
    assert!(output.contains(expected), "{expected}\n---\n{output}");
}

/// The deploy gate refuses it too, in the same words, through the check
/// `serve` runs: otherwise the release passes `validate` and its replicas
/// never start.
#[test]
fn validate_refuses_store_query_published_to_the_unauthorized_role() {
    let dir = metadata_dir(&[]);
    let output = Command::new(engine_binary())
        .args(["validate", "--metadata-dir"])
        .arg(&dir)
        .env("DONAT_DATABASE_URL", validate_db())
        .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "user")
        .output()
        .expect("run donat validate");
    let mut said = String::from_utf8_lossy(&output.stdout).into_owned();
    said.push_str(&String::from_utf8_lossy(&output.stderr));
    assert!(!output.status.success(), "validate passed:\n{said}");
    let expected = "serve would refuse to start: context.store_query is published to `user`, the role an unauthenticated request runs as; a stored query belongs to a person";
    assert!(said.contains(expected), "{expected}\n---\n{said}");

    // A role that may not store is a deployment `serve` starts, and so is
    // this gate's.
    let output = Command::new(engine_binary())
        .args(["validate", "--metadata-dir"])
        .arg(&dir)
        .env("DONAT_DATABASE_URL", validate_db())
        .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")
        .output()
        .expect("run donat validate");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The journal's own refusal of that role goes through the same gate: a
/// journal readable by the role every unauthenticated request runs as is a
/// deployment `serve` refuses, so `validate` refuses it too, in the same words.
#[test]
fn validate_refuses_a_journal_read_by_the_unauthorized_role() {
    let mcp = format!("{MCP}journal:\n  permissions:\n    - {{ role: viewer, rows: shared }}\n");
    let dir = metadata_dir(&[("mcp.yaml", mcp.as_str())]);
    let output = Command::new(engine_binary())
        .args(["validate", "--metadata-dir"])
        .arg(&dir)
        .env("DONAT_DATABASE_URL", validate_db())
        .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "viewer")
        .output()
        .expect("run donat validate");
    let mut said = String::from_utf8_lossy(&output.stdout).into_owned();
    said.push_str(&String::from_utf8_lossy(&output.stderr));
    assert!(!output.status.success(), "validate passed:\n{said}");
    let expected = "serve would refuse to start: journal.permissions names `viewer` (rows: shared), the role an unauthenticated request runs as; the journal is read by a person";
    assert!(said.contains(expected), "{expected}\n---\n{said}");
}

// --------------------------------------------------------- the store tool

/// Where the stored-query fixtures live, under the fixture root.
const STORED: &str = "mcp/stored_queries";

/// What the served deployment publishes: a saved query for both roles, a
/// second saved query and a table tool for `user`, a table tool for `viewer`,
/// the context tools for both — and `store_query` for `user` alone.
const SERVED_MCP: &str = "\
tools:
  - name: pets_available
    description: List available pets by id.
    source: { saved_query: { collection: agent, query: AvailablePets } }
    permissions: [user, viewer]
    arguments: { limit: Maximum number of pets. }
  - name: pets_by_category
    description: List the pets of one category.
    source: { saved_query: { collection: agent, query: PetsByCategory } }
    permissions: [user]
    arguments: { category: The category's name. }
table_tools:
  - table: { schema: public, name: pet }
    operations:
      - { operation: query, name: pets_lookup, description: Search pets with a filter., permissions: [user] }
      - { operation: query, name: pets_lookup_viewer, description: Search pets by name., permissions: [viewer] }
context:
  permissions: [user, viewer]
  instructions: Pets are identified by id.
  store_query:
    permissions: [user]
";

/// The deployment the stored-query fixtures run against, with `mcp` as its
/// `mcp.yaml`, not yet started.
fn served_with(suite: &str, mcp: &str) -> Running {
    let s = Suite::new(suite).start();
    s.setup_v1q(&format!("{STORED}/setup.yaml"));
    s.set_mcp_metadata(serde_yaml::from_str::<McpMetadata>(mcp).expect("mcp.yaml parses"));
    s
}

fn served(suite: &str) -> Running {
    served_with(suite, SERVED_MCP)
}

/// A request as `role`, made by the person `subject` when there is one.
fn as_person(role: &str, subject: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![("X-Donat-Role".to_string(), role.to_string())];
    if let Some(subject) = subject {
        headers.push(("X-Donat-User-Id".to_string(), subject.to_string()));
    }
    headers
}

/// Call `store_query` with `headers` and return the JSON-RPC `result`.
#[track_caller]
fn store_with(s: &Running, headers: &[(String, String)], arguments: Json) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "store_query", "arguments": arguments }
        }),
        headers,
    );
    assert_eq!(status, 200, "{response}");
    assert!(response.get("error").is_none(), "{response}");
    response["result"].clone()
}

/// The path of a pair `role`, as `subject`, stores: the call must succeed.
#[track_caller]
fn stored_path(s: &Running, role: &str, subject: &str, arguments: Json) -> String {
    let result = store_with(s, &as_person(role, Some(subject)), arguments);
    assert_eq!(result["isError"], json!(false), "{result}");
    result["structuredContent"]["path"]
        .as_str()
        .unwrap_or_else(|| panic!("a store returns its path: {result}"))
        .to_string()
}

/// The message of a refusal: the call must fail, with no structured result.
#[track_caller]
fn message_of(result: &Json) -> String {
    assert_eq!(result["isError"], json!(true), "{result}");
    assert!(
        result.get("structuredContent").is_none(),
        "a refusal carries no structured result: {result}"
    );
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("a refusal carries its message as text: {result}"))
        .to_string()
}

/// What `role`, as `subject`, is refused with.
#[track_caller]
fn refusal(s: &Running, role: &str, subject: Option<&str>, arguments: Json) -> String {
    message_of(&store_with(s, &as_person(role, subject), arguments))
}

/// A question, the call `pets_lookup` accepts from `user`, and no tags.
fn sold(question: &str) -> Json {
    json!({
        "nl_query": question,
        "tool": "pets_lookup",
        "arguments": { "where": { "status": { "_eq": "sold" } } }
    })
}

fn database(s: &Running) -> postgres::Client {
    postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect to the suite database")
}

/// How many rows `donat.stored_query` holds, live and superseded.
fn rows(s: &Running) -> i64 {
    database(s)
        .query_one("SELECT count(*) FROM donat.stored_query", &[])
        .expect("count the stored queries")
        .get(0)
}

/// One row of `donat.stored_query` as the tests read it.
#[derive(Debug, PartialEq)]
struct Pair {
    path: String,
    role: String,
    subject: String,
    tenant: String,
    question: String,
    tool: String,
    arguments: Json,
    tags: Vec<String>,
    superseded: bool,
}

/// Every row, live ones first, then by question and by the call.
fn pairs(s: &Running) -> Vec<Pair> {
    database(s)
        .query(
            "SELECT id::text, role, subject, tenant, question, tool, arguments::text, tags, \
                    superseded_at IS NOT NULL \
             FROM donat.stored_query \
             ORDER BY superseded_at IS NOT NULL, question, arguments::text",
            &[],
        )
        .expect("read the stored queries")
        .into_iter()
        .map(|row| Pair {
            path: format!("stored_queries/{}", row.get::<_, String>(0)),
            role: row.get(1),
            subject: row.get(2),
            tenant: row.get(3),
            question: row.get(4),
            tool: row.get(5),
            arguments: serde_json::from_str(&row.get::<_, String>(6)).expect("arguments are JSON"),
            tags: row.get(7),
            superseded: row.get(8),
        })
        .collect()
}

/// The names `tools/list` gives `role`, in order.
#[track_caller]
fn listed_tools(s: &Running, role: &str) -> Vec<String> {
    let (status, response) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
        &as_person(role, None),
    );
    assert_eq!(status, 200, "{response}");
    response["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("tools/list returns a list: {response}"))
        .iter()
        .map(|tool| {
            tool["name"]
                .as_str()
                .expect("a tool has a name")
                .to_string()
        })
        .collect()
}

#[test]
fn mcp_stored_queries_tool() {
    let s = served("mcp_stored_queries_tool");

    for fixture in [
        "tools_list_store_query_user.yaml",
        "tools_list_store_query_viewer.yaml",
        "store_query_tool_not_published_rejected.yaml",
        "store_query_unknown_tool_rejected.yaml",
        "store_query_arguments_refused_rejected.yaml",
        "store_query_context_tool_rejected.yaml",
        "store_query_unknown_argument_rejected.yaml",
        "store_query_without_subject_rejected.yaml",
        "store_query_role_without_tool_rejected.yaml",
    ] {
        s.check_query_f(&format!("{STORED}/{fixture}"), Transport::Http);
    }
    // Every case so far was a refusal, and a refusal writes nothing.
    assert_eq!(rows(&s), 0);

    s.check_query_f(
        &format!("{STORED}/store_query_stores.yaml"),
        Transport::Http,
    );
    // What was kept is what was sent, for the caller the session named: the
    // question, the call, the tags split on commas — and nothing an argument
    // could have said about whose it is.
    assert_eq!(
        pairs(&s),
        [Pair {
            path: "stored_queries/714e864d-94d8-8f43-af9a-5824add3a658".to_string(),
            role: "user".to_string(),
            subject: "alice".to_string(),
            tenant: String::new(),
            question: "Which pets have we sold?".to_string(),
            tool: "pets_lookup".to_string(),
            arguments: json!({
                "columns": ["id", "name"],
                "where": { "status": { "_eq": "sold" } },
                "order_by": { "id": "asc" }
            }),
            tags: vec!["inventory".to_string(), "sales".to_string()],
            superseded: false,
        }]
    );
    // It expires ninety days after it was stored.
    let days: f64 = database(&s)
        .query_one(
            "SELECT extract(epoch FROM expires_at - stored_at)::float8 / 86400 \
             FROM donat.stored_query",
            &[],
        )
        .expect("read the expiry")
        .get(0);
    assert!((days - 90.0).abs() < 0.1, "expires after {days} days");

    s.teardown_v1q(&format!("{STORED}/teardown.yaml"));
}

#[test]
fn store_query_is_listed_after_the_read_tools_for_a_role_that_may_store() {
    let s = served("mcp_stored_queries_listing");
    assert_eq!(
        listed_tools(&s, "user"),
        [
            "get_instructions",
            "recall_queries",
            "list_stored_queries",
            "describe_schema",
            "get_context",
            "store_query",
            "remember_fact",
            "recall_facts",
            "pets_available",
            "pets_by_category",
            "pets_lookup",
        ]
    );
    assert_eq!(
        listed_tools(&s, "viewer"),
        [
            "get_instructions",
            "recall_queries",
            "list_stored_queries",
            "describe_schema",
            "get_context",
            "pets_available",
            "pets_lookup_viewer",
        ]
    );
    assert_eq!(listed_tools(&s, "status_viewer"), Vec::<String>::new());
}

#[test]
fn store_query_is_absent_without_the_block() {
    // The context tools are published and nobody may store: the name is not
    // a tool at all, for any role, as it is not in a deployment with no
    // `context:` section.
    let without = SERVED_MCP.replace("  store_query:\n    permissions: [user]\n", "");
    assert_ne!(without, SERVED_MCP);
    let s = served_with("mcp_stored_queries_absent", &without);
    for role in ["user", "viewer"] {
        assert!(
            !listed_tools(&s, role).contains(&"store_query".to_string()),
            "{role}"
        );
        assert_eq!(
            refusal(&s, role, Some("alice"), sold("Which pets have we sold?")),
            "unknown tool",
            "{role}"
        );
    }
    assert_eq!(rows(&s), 0);
}

#[test]
fn every_store_query_refusal_says_why() {
    let s = served("mcp_stored_queries_refusals");
    let question = "Which pets have we sold?";
    let call = |change: &dyn Fn(&mut Json)| {
        let mut arguments = sold(question);
        change(&mut arguments);
        arguments
    };
    let cases: Vec<(Json, String)> = vec![
        // An argument the tool does not declare — a scope least of all.
        (
            call(&|a| a["role"] = json!("viewer")),
            "unknown argument".to_string(),
        ),
        (
            call(&|a| a["tenant"] = json!("tenant-beta")),
            "unknown argument".to_string(),
        ),
        // The question.
        (
            json!({ "tool": "pets_lookup", "arguments": {} }),
            "nl_query must be a non-empty string".to_string(),
        ),
        (
            call(&|a| a["nl_query"] = json!(7)),
            "nl_query must be a non-empty string".to_string(),
        ),
        (
            call(&|a| a["nl_query"] = json!("  \t ")),
            "nl_query must be a non-empty string".to_string(),
        ),
        (
            call(&|a| a["nl_query"] = json!("Which pets\nhave we sold?")),
            "nl_query must be one line".to_string(),
        ),
        (
            call(&|a| a["nl_query"] = json!("Which pets\u{2028}have we sold?")),
            "nl_query must be one line".to_string(),
        ),
        (
            call(&|a| a["nl_query"] = json!("x".repeat(513))),
            "nl_query must be at most 512 bytes".to_string(),
        ),
        (
            call(&|a| a["nl_query"] = json!("Which pets\u{202e} have we sold?")),
            "nl_query contains a control or bidirectional formatting character".to_string(),
        ),
        (
            call(&|a| a["nl_query"] = json!("Which pets\thave we sold?")),
            "nl_query contains a control or bidirectional formatting character".to_string(),
        ),
        (
            call(&|a| a["nl_query"] = json!("Which pets\u{200b} have we sold?")),
            "nl_query contains an invisible character (U+200B)".to_string(),
        ),
        // The tool.
        (
            json!({ "nl_query": question, "arguments": {} }),
            "tool must be a non-empty string".to_string(),
        ),
        (
            call(&|a| a["tool"] = json!("")),
            "tool must be a non-empty string".to_string(),
        ),
        (
            call(&|a| a["tool"] = json!(["pets_lookup"])),
            "tool must be a non-empty string".to_string(),
        ),
        (
            call(&|a| a["tool"] = json!("pets\u{202e}lookup")),
            "tool contains a control or bidirectional formatting character".to_string(),
        ),
        (
            call(&|a| a["tool"] = json!("pets\u{e0041}lookup")),
            "tool contains an invisible character (U+E0041)".to_string(),
        ),
        (
            call(&|a| a["tool"] = json!("get_context")),
            "tool `get_context` is one of the engine's context tools; name a published business tool"
                .to_string(),
        ),
        (
            call(&|a| a["tool"] = json!("store_query")),
            "tool `store_query` is one of the engine's context tools; name a published business tool"
                .to_string(),
        ),
        (
            call(&|a| a["tool"] = json!("pets_lookup_viewer")),
            "tool `pets_lookup_viewer` is not published to role `user`".to_string(),
        ),
        // The arguments.
        (
            json!({ "nl_query": question, "tool": "pets_lookup" }),
            "arguments must be an object".to_string(),
        ),
        (
            call(&|a| a["arguments"] = json!("where status is sold")),
            "arguments must be an object".to_string(),
        ),
        (
            call(&|a| a["arguments"] = json!([{ "limit": 1 }])),
            "arguments must be an object".to_string(),
        ),
        (
            // `{"where":{"name":{"_eq":"…"}}}` is 29 bytes around the value.
            call(&|a| a["arguments"] = json!({ "where": { "name": { "_eq": "x".repeat(4_068) } } })),
            "arguments is 4097 bytes; at most 4096 are allowed".to_string(),
        ),
        (
            call(&|a| a["arguments"] = json!({ "where": { "name": { "_eq": "a\u{202e}b" } } })),
            "arguments contains a control or bidirectional formatting character".to_string(),
        ),
        (
            call(&|a| a["arguments"] = json!({ "where": { "name": { "_eq": "a\u{2060}b" } } })),
            "arguments contains an invisible character (U+2060)".to_string(),
        ),
        // The tags.
        (
            call(&|a| a["tags"] = json!(["sales"])),
            "tags must be a string".to_string(),
        ),
        (
            call(&|a| {
                a["tags"] = json!((0..17).map(|n| format!("t{n}")).collect::<Vec<_>>().join(","))
            }),
            "tags holds 17 tags; at most 16 are allowed".to_string(),
        ),
        (
            call(&|a| a["tags"] = json!("sales, two words")),
            "tag `two words` must be 1 to 32 letters, digits, `-` or `_`".to_string(),
        ),
        // The proof: what the tool itself would answer the caller's role.
        (
            call(&|a| a["arguments"] = json!({ "where": { "order_item_id": { "_eq": 1 } } })),
            "tool `pets_lookup` refuses these arguments for role `user`: 'where' contains unknown relationship"
                .to_string(),
        ),
        (
            call(&|a| a["arguments"] = json!({ "page": 2 })),
            "tool `pets_lookup` refuses these arguments for role `user`: unknown argument"
                .to_string(),
        ),
        (
            json!({
                "nl_query": "Which pets are available?",
                "tool": "pets_available",
                "arguments": { "limit": "two", "status": "available" }
            }),
            "tool `pets_available` has no argument `status` (declared: limit); argument `limit` of tool `pets_available` must be an integer"
                .to_string(),
        ),
        (
            json!({
                "nl_query": "Which dogs do we have?",
                "tool": "pets_by_category",
                "arguments": {}
            }),
            "tool `pets_by_category` requires argument `category`".to_string(),
        ),
    ];
    for (arguments, expected) in &cases {
        assert_eq!(
            &refusal(&s, "user", Some("alice"), arguments.clone()),
            expected,
            "{arguments}"
        );
    }

    // What follows the colon in a proof's refusal is what the tool itself
    // answers the same call: the proof is the call path, not a copy of it.
    let (status, live) = s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "pets_lookup",
                "arguments": { "where": { "order_item_id": { "_eq": 1 } } }
            }
        }),
        &as_person("user", Some("alice")),
    );
    assert_eq!(status, 200, "{live}");
    assert_eq!(
        message_of(&live["result"]),
        "'where' contains unknown relationship"
    );

    // A call nothing above refuses still needs somebody to keep it for.
    for nobody in [None, Some("")] {
        assert_eq!(
            refusal(&s, "user", nobody, sold(question)),
            "store_query needs to know who is storing: the request carries no x-donat-user-id",
            "{nobody:?}"
        );
    }
    // A role that was not given the tool is told that and nothing else,
    // whatever it sends.
    for arguments in [sold(question), json!({ "role": "user" }), json!({})] {
        assert_eq!(
            refusal(&s, "viewer", Some("alice"), arguments.clone()),
            "tool is not available for this role",
            "{arguments}"
        );
    }

    // None of it wrote a row.
    assert_eq!(rows(&s), 0);

    // The widest question and the largest arguments are stored.
    stored_path(
        &s,
        "user",
        "alice",
        json!({
            "nl_query": "é".repeat(256),
            "tool": "pets_lookup",
            "arguments": { "where": { "name": { "_eq": "x".repeat(4_067) } } },
            "tags": " a, ,b ,"
        }),
    );
    let kept = pairs(&s);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].tags, ["a", "b"]);
    // An optional argument given as null is one that was not given.
    let mut untagged = sold(question);
    untagged["tags"] = Json::Null;
    stored_path(&s, "user", "alice", untagged);
    assert_eq!(rows(&s), 2);
}

#[test]
fn an_unknown_tool_and_a_hidden_one_are_refused_alike() {
    let s = served("mcp_stored_queries_oracle");
    let attempt = |tool: &str| {
        store_with(
            &s,
            &as_person("user", Some("alice")),
            json!({ "nl_query": "Which pets are called Rex?", "tool": tool, "arguments": {} }),
        )
    };
    // `pets_lookup_viewer` is published to another role; `pets_archive` to
    // nobody. The two answers differ in the name the caller sent and in
    // nothing else, so the tool cannot be used to ask which tools exist.
    let hidden = attempt("pets_lookup_viewer");
    let unknown = attempt("pets_archive");
    assert_eq!(
        message_of(&hidden),
        "tool `pets_lookup_viewer` is not published to role `user`"
    );
    assert_eq!(
        message_of(&unknown),
        "tool `pets_archive` is not published to role `user`"
    );
    let renamed: Json = serde_json::from_str(
        &serde_json::to_string(&hidden)
            .expect("a result serializes")
            .replace("pets_lookup_viewer", "pets_archive"),
    )
    .expect("a result parses");
    assert_eq!(renamed, unknown);
    assert_eq!(rows(&s), 0);
}

#[test]
fn store_query_text_is_the_json_of_the_structured_result() {
    let s = served("mcp_stored_queries_text");
    let result = store_with(
        &s,
        &as_person("user", Some("alice")),
        sold("Which pets have we sold?"),
    );
    assert_eq!(result["isError"], json!(false), "{result}");
    assert_eq!(
        result["structuredContent"],
        json!({ "path": "stored_queries/714e864d-94d8-8f43-af9a-5824add3a658" })
    );
    let content = result["content"].as_array().expect("content");
    assert_eq!(content.len(), 1, "{result}");
    assert_eq!(content[0]["type"], json!("text"));
    let text = content[0]["text"].as_str().expect("text");
    assert_eq!(
        serde_json::from_str::<Json>(text).expect("the text is JSON"),
        result["structuredContent"]
    );
}

#[test]
fn a_pair_is_kept_for_the_role_and_the_person_the_session_names() {
    let s = served("mcp_stored_queries_owner");
    let question = "Which pets have we sold?";
    let alice = stored_path(&s, "user", "alice", sold(question));
    let bob = stored_path(&s, "user", "bob", sold(question));
    // The same question from two people is two pairs, each its owner's.
    assert_ne!(alice, bob);
    assert_eq!(alice, "stored_queries/714e864d-94d8-8f43-af9a-5824add3a658");
    let kept = pairs(&s);
    let owners: Vec<(&str, &str, &str, &str)> = kept
        .iter()
        .map(|pair| {
            (
                pair.path.as_str(),
                pair.role.as_str(),
                pair.subject.as_str(),
                pair.tenant.as_str(),
            )
        })
        .collect();
    let mut expected = vec![
        (alice.as_str(), "user", "alice", ""),
        (bob.as_str(), "user", "bob", ""),
    ];
    expected.sort();
    let mut actual = owners.clone();
    actual.sort();
    assert_eq!(actual, expected);
    // The space around a question is not part of it: the same pair.
    assert_eq!(
        stored_path(&s, "user", "alice", sold(&format!("  {question} \n"))),
        alice
    );
    assert_eq!(rows(&s), 2);
}

#[test]
fn the_same_question_updates_in_place_and_keeps_one_previous_call() {
    let s = served("mcp_stored_queries_supersede");
    let question = "Which pets have we sold?";
    let with_status = |status: &str| {
        json!({
            "nl_query": question,
            "tool": "pets_lookup",
            "arguments": { "where": { "status": { "_eq": status } } },
            "tags": status
        })
    };
    let arguments = |status: &str| json!({ "where": { "status": { "_eq": status } } });

    let path = stored_path(&s, "user", "alice", with_status("sold"));
    assert_eq!(rows(&s), 1);

    // Another call for the same question: the pair is updated where it is,
    // and the call it replaces is kept beside it, superseded.
    assert_eq!(
        stored_path(&s, "user", "alice", with_status("pending")),
        path
    );
    let kept = pairs(&s);
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert_eq!(
        (&kept[0].path, &kept[0].arguments, kept[0].superseded),
        (&path, &arguments("pending"), false)
    );
    assert_eq!(kept[0].tags, ["pending"]);
    assert_eq!(
        (&kept[1].arguments, kept[1].superseded),
        (&arguments("sold"), true)
    );
    assert_eq!(kept[1].tags, ["sold"]);
    assert_ne!(kept[1].path, path, "a superseded copy has an id of its own");
    assert_eq!(
        (
            kept[1].role.as_str(),
            kept[1].subject.as_str(),
            kept[1].question.as_str()
        ),
        ("user", "alice", question)
    );

    // A third: one version back and no more. The first call is gone.
    assert_eq!(
        stored_path(&s, "user", "alice", with_status("available")),
        path
    );
    let kept = pairs(&s);
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert_eq!(
        (&kept[0].path, &kept[0].arguments, kept[0].superseded),
        (&path, &arguments("available"), false)
    );
    assert_eq!(
        (&kept[1].arguments, kept[1].superseded),
        (&arguments("pending"), true)
    );

    // The pair keeps the day it was first stored.
    let (first, last): (f64, f64) = {
        let row = database(&s)
            .query_one(
                "SELECT extract(epoch FROM created_at)::float8, \
                        extract(epoch FROM stored_at)::float8 \
                 FROM donat.stored_query WHERE superseded_at IS NULL",
                &[],
            )
            .expect("read the live pair");
        (row.get(0), row.get(1))
    };
    assert!(first < last, "created {first}, last stored {last}");

    // Another person's pair for the same question is nothing to do with it.
    stored_path(&s, "user", "bob", with_status("sold"));
    assert_eq!(rows(&s), 3);
}

#[test]
fn an_identical_store_keeps_no_copy() {
    let s = served("mcp_stored_queries_identical");
    let question = "Which pets have we sold?";
    let path = stored_path(&s, "user", "alice", sold(question));
    let stored_at = |s: &Running| -> f64 {
        database(s)
            .query_one(
                "SELECT extract(epoch FROM stored_at)::float8 FROM donat.stored_query",
                &[],
            )
            .expect("read the pair")
            .get(0)
    };
    let first = stored_at(&s);

    assert_eq!(stored_path(&s, "user", "alice", sold(question)), path);
    let kept = pairs(&s);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(!kept[0].superseded);
    // Nothing was copied, and the pair is as fresh as its last store.
    assert!(stored_at(&s) > first);

    // The tags are part of what is stored: other tags are another version.
    let mut tagged = sold(question);
    tagged["tags"] = json!("sales");
    assert_eq!(stored_path(&s, "user", "alice", tagged), path);
    let kept = pairs(&s);
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert_eq!(kept[0].tags, ["sales"]);
    assert!(kept[1].superseded && kept[1].tags.is_empty(), "{kept:?}");
}

#[test]
fn two_concurrent_first_stores_make_one_pair() {
    let s = served("mcp_stored_queries_concurrent");
    let url = format!("{}/mcp", s.base_url());
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "store_query", "arguments": sold("Which pets have we sold?") }
    });
    let start = std::sync::Arc::new(std::sync::Barrier::new(8));
    let callers: Vec<_> = (0..8)
        .map(|_| {
            let (url, body, start) = (url.clone(), body.clone(), start.clone());
            std::thread::spawn(move || {
                let http = reqwest::blocking::Client::new();
                start.wait();
                let response: Json = http
                    .post(url)
                    .header("Accept", "application/json, text/event-stream")
                    .header("MCP-Protocol-Version", "2025-06-18")
                    .header("X-Donat-Role", "user")
                    .header("X-Donat-User-Id", "alice")
                    .json(&body)
                    .send()
                    .expect("the request is answered")
                    .json()
                    .expect("the answer is JSON");
                response["result"].clone()
            })
        })
        .collect();
    for caller in callers {
        let result = caller.join().expect("a caller finishes");
        // Whoever came second met the first on the pair's id and updated it:
        // nobody is refused.
        assert_eq!(result["isError"], json!(false), "{result}");
        assert_eq!(
            result["structuredContent"]["path"],
            json!("stored_queries/714e864d-94d8-8f43-af9a-5824add3a658")
        );
    }
    let kept = pairs(&s);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(!kept[0].superseded);
}

#[test]
fn the_two_hundred_and_first_question_evicts_the_oldest() {
    let s = served("mcp_stored_queries_ceiling");
    let question = |n: usize| format!("Which pets have we sold, asked for the {n}th time?");
    for n in 0..200 {
        stored_path(&s, "user", "alice", sold(&question(n)));
    }
    assert_eq!(rows(&s), 200);
    // Bob's pairs are not Alice's ceiling.
    stored_path(&s, "user", "bob", sold(&question(0)));
    assert_eq!(rows(&s), 201);

    // Storing a question Alice already holds displaces nothing.
    let mut again = sold(&question(7));
    again["tags"] = json!("again");
    stored_path(&s, "user", "alice", again);
    let alices = |s: &Running| -> Vec<String> {
        database(s)
            .query(
                "SELECT question FROM donat.stored_query \
                 WHERE subject = 'alice' AND superseded_at IS NULL ORDER BY stored_at, id",
                &[],
            )
            .expect("read Alice's pairs")
            .into_iter()
            .map(|row| row.get(0))
            .collect()
    };
    assert_eq!(alices(&s).len(), 200);
    assert_eq!(alices(&s)[0], question(0));

    // The 201st question takes the place of the one stored longest ago.
    stored_path(&s, "user", "alice", sold(&question(200)));
    let held = alices(&s);
    assert_eq!(held.len(), 200);
    assert!(!held.contains(&question(0)), "the oldest pair was evicted");
    assert_eq!(held[0], question(1));
    assert_eq!(held[199], question(200));
    // Bob still holds his.
    let bobs: i64 = database(&s)
        .query_one(
            "SELECT count(*) FROM donat.stored_query WHERE subject = 'bob'",
            &[],
        )
        .expect("count Bob's pairs")
        .get(0);
    assert_eq!(bobs, 1);
}

// ------------------------------------------------------- recall and list

const AVAILABLE_PETS: &str = "\
---
question: Which pets are available?
tool: pets_available
arguments:
  limit: 2
roles: [user, viewer]
tags: [catalogue]
---
";

const SOLD_PETS_WITH_NOTES: &str = "\
---
question: Which pets have we sold?
tool: pets_lookup
arguments:
  columns: [id, name]
  where: { status: { _eq: sold } }
  order_by: { id: asc }
roles: [user]
tags: [inventory, sales]
source: analyst
---
Sold pets stay in the table; nothing is deleted.
";

const DOGS: &str = "\
---
question: Which dogs do we have?
tool: pets_by_category
arguments:
  category: dog
roles: [user]
---
";

/// The served deployment with three examples an analyst wrote — `viewer` may
/// read the first — not yet started.
fn with_examples(suite: &str) -> Running {
    let s = served(suite);
    for (rel, text) in [
        ("examples/available-pets.md", AVAILABLE_PETS),
        ("examples/sold-pets.md", SOLD_PETS_WITH_NOTES),
        ("examples/dogs.md", DOGS),
    ] {
        s.add_knowledge_file(rel, text);
    }
    s
}

/// That deployment over a table that already holds pairs: the rows of
/// `seed_stored_queries.yaml`, most of which must not be served.
fn remembering(suite: &str) -> Running {
    let s = with_examples(suite);
    s.setup_v1q(&format!("{STORED}/seed_stored_queries.yaml"));
    s
}

/// Keep the seeded pair that has expired in the table for as long as the
/// returned connection lives.
///
/// A deployment that lets a role store sweeps expired rows as it starts, and
/// the sweep skips a row another transaction holds. The read must leave an
/// expired pair out whether or not the sweep has reached it, so the cases
/// that pin that hold the row: it is there, and it is not served.
#[must_use]
fn expired_pair_held(s: &Running) -> postgres::Client {
    let mut holder = database(s);
    holder
        .batch_execute("BEGIN")
        .expect("open the transaction that holds the row");
    let held = holder
        .query(
            "SELECT id FROM donat.stored_query \
             WHERE id = '00000000-0000-8000-8000-000000000003' AND expires_at <= now() \
             FOR UPDATE",
            &[],
        )
        .expect("hold the expired pair");
    assert_eq!(held.len(), 1, "the seed holds one expired pair");
    holder
}

/// Call a tool with `headers` and return the JSON-RPC `result`.
#[track_caller]
fn call_with(s: &Running, headers: &[(String, String)], tool: &str, arguments: Json) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": tool, "arguments": arguments }
        }),
        headers,
    );
    assert_eq!(status, 200, "{response}");
    assert!(response.get("error").is_none(), "{response}");
    response["result"].clone()
}

/// The structured result of a call that must succeed.
#[track_caller]
fn structured(s: &Running, headers: &[(String, String)], tool: &str, arguments: Json) -> Json {
    let result = call_with(s, headers, tool, arguments);
    assert_eq!(result["isError"], json!(false), "{result}");
    result["structuredContent"].clone()
}

/// The questions `list_stored_queries` gives the caller, in order.
#[track_caller]
fn listed_questions(s: &Running, headers: &[(String, String)], arguments: Json) -> Vec<String> {
    structured(s, headers, "list_stored_queries", arguments)["queries"]
        .as_array()
        .expect("a list of queries")
        .iter()
        .map(|query| query["nl_query"].as_str().expect("a question").to_string())
        .collect()
}

/// The questions of the pairs the caller's agent stored, as the caller is
/// listed them: most recently stored first.
#[track_caller]
fn stored_questions(s: &Running, headers: &[(String, String)]) -> Vec<String> {
    listed_questions(s, headers, json!({ "source": "agent" }))
}

/// The questions `recall_queries` matches for the caller, best first, each
/// with its source.
#[track_caller]
fn recalled(s: &Running, headers: &[(String, String)], question: &str) -> Vec<(String, String)> {
    structured(
        s,
        headers,
        "recall_queries",
        json!({ "question": question, "limit": 20 }),
    )["matches"]
        .as_array()
        .expect("a list of matches")
        .iter()
        .map(|found| {
            (
                found["nl_query"].as_str().expect("a question").to_string(),
                found["source"].as_str().expect("a source").to_string(),
            )
        })
        .collect()
}

#[test]
fn mcp_stored_queries_recall_and_list() {
    let s = remembering("mcp_stored_queries_recall");
    let _held = expired_pair_held(&s);
    for fixture in [
        "recall_queries_merges_stored.yaml",
        "recall_queries_stored_outranks.yaml",
        "recall_queries_other_subject.yaml",
        "recall_queries_viewer_sees_no_stored.yaml",
        "list_stored_queries_all.yaml",
        "list_stored_queries_agent_source.yaml",
    ] {
        s.check_query_f(&format!("{STORED}/{fixture}"), Transport::Http);
    }
    // Reading wrote nothing and removed nothing: what is not served is not
    // removed by being asked for, and the expired pair was in the table for
    // every one of those reads.
    assert_eq!(rows(&s), 9);
    s.teardown_v1q(&format!("{STORED}/teardown.yaml"));
}

#[test]
fn a_stored_pair_is_recalled_and_listed_by_its_writer() {
    // What `store_query` says of itself: recall_queries and
    // list_stored_queries return the pair to the caller next time.
    let s = with_examples("mcp_stored_queries_round_trip");
    let alice = as_person("user", Some("alice"));
    let question = "Which pets were sold this week?";
    let mut call = sold(question);
    call["tags"] = json!("weekly, sales");
    let path = stored_path(&s, "user", "alice", call);

    let expected = json!({
        "nl_query": question,
        "tool": "pets_lookup",
        "arguments": { "where": { "status": { "_eq": "sold" } } },
        "tags": "weekly,sales",
        "source": "agent",
        "path": path,
    });
    let listed = structured(
        &s,
        &alice,
        "list_stored_queries",
        json!({ "source": "agent" }),
    );
    assert_eq!(listed, json!({ "queries": [expected] }));

    let found = structured(
        &s,
        &alice,
        "recall_queries",
        json!({ "question": question, "limit": 1 }),
    );
    let mut scored = expected.clone();
    // The six words of the question, and five more for the whole of it.
    scored["score"] = json!(11);
    assert_eq!(found, json!({ "matches": [scored] }));

    // Storing the question again with another call is what is recalled next:
    // the call it replaced is kept in the table and never served.
    let mut newer = sold(question);
    newer["arguments"] = json!({ "where": { "status": { "_eq": "sold" } }, "limit": 5 });
    assert_eq!(stored_path(&s, "user", "alice", newer), path);
    assert_eq!(rows(&s), 2);
    let listed = structured(
        &s,
        &alice,
        "list_stored_queries",
        json!({ "source": "agent" }),
    );
    assert_eq!(
        listed["queries"],
        json!([{
            "nl_query": question,
            "tool": "pets_lookup",
            "arguments": { "where": { "status": { "_eq": "sold" } }, "limit": 5 },
            "tags": "",
            "source": "agent",
            "path": path,
        }])
    );
}

#[test]
fn recall_text_is_the_json_of_the_structured_result_with_stored_pairs() {
    // A stored pair is in `content` too: it is served to nobody but the
    // person whose agent wrote it, and a client that ignores
    // `structuredContent` would otherwise have a memory it cannot read.
    let s = remembering("mcp_stored_queries_recall_text");
    let alice = as_person("user", Some("alice"));
    for (tool, arguments) in [
        (
            "recall_queries",
            json!({ "question": "Which dogs have we sold?" }),
        ),
        ("list_stored_queries", json!({})),
    ] {
        let result = call_with(&s, &alice, tool, arguments);
        assert_eq!(result["isError"], json!(false), "{result}");
        let content = result["content"].as_array().expect("content");
        assert_eq!(content.len(), 1, "{result}");
        assert_eq!(content[0]["type"], json!("text"));
        let text = content[0]["text"].as_str().expect("text");
        assert!(
            text.contains("stored_queries/00000000-0000-8000-8000-000000000001"),
            "{text}"
        );
        assert_eq!(
            serde_json::from_str::<Json>(text).expect("the text is JSON"),
            result["structuredContent"]
        );
    }
}

#[test]
fn a_caller_without_a_subject_is_served_hand_written_examples_only() {
    let s = remembering("mcp_stored_queries_no_subject");
    // `user` may store, and this request says who nobody is: there is no
    // person whose pairs these could be.
    let nobody = as_person("user", None);
    assert_eq!(
        listed_questions(&s, &nobody, json!({})),
        [
            "Which pets are available?",
            "Which dogs do we have?",
            "Which pets have we sold?",
        ]
    );
    assert_eq!(stored_questions(&s, &nobody), Vec::<String>::new());
    assert!(
        recalled(&s, &nobody, "Which dogs have we sold?")
            .iter()
            .all(|(_, source)| source != "agent")
    );
    // An empty subject is no subject.
    let empty = vec![
        ("X-Donat-Role".to_string(), "user".to_string()),
        ("X-Donat-User-Id".to_string(), String::new()),
    ];
    assert_eq!(stored_questions(&s, &empty), Vec::<String>::new());
}

#[test]
fn list_stored_queries_filters_and_cuts_across_both_sources() {
    let s = remembering("mcp_stored_queries_list");
    let alice = as_person("user", Some("alice"));
    // The limit counts the hand-written examples first.
    assert_eq!(
        listed_questions(&s, &alice, json!({ "limit": 4 })),
        [
            "Which pets are available?",
            "Which dogs do we have?",
            "Which pets have we sold?",
            "How many cats are pending?",
        ]
    );
    assert_eq!(listed_questions(&s, &alice, json!({ "limit": 2 })).len(), 2);
    // A source filters before the limit cuts.
    assert_eq!(
        listed_questions(&s, &alice, json!({ "source": "agent", "limit": 1 })),
        ["How many cats are pending?"]
    );
    // `user` is the source of a file that names none — never of a stored
    // pair — and a file's own source is its own.
    assert_eq!(
        listed_questions(&s, &alice, json!({ "source": "user" })),
        ["Which pets are available?", "Which dogs do we have?"]
    );
    assert_eq!(
        listed_questions(&s, &alice, json!({ "source": "analyst" })),
        ["Which pets have we sold?"]
    );
    assert_eq!(
        listed_questions(&s, &alice, json!({ "source": "nobody" })),
        Vec::<String>::new()
    );
    // Bob's memory is Bob's.
    assert_eq!(
        stored_questions(&s, &as_person("user", Some("bob"))),
        ["Which dogs did we sell last?"]
    );
    // Someone who stored nothing is listed nothing stored.
    assert_eq!(
        stored_questions(&s, &as_person("user", Some("carol"))),
        Vec::<String>::new()
    );
    // A role that may not store is listed what an analyst wrote for it, and
    // asking for the agent's is asking for a source nothing of its has.
    let viewer = as_person("viewer", Some("alice"));
    assert_eq!(
        listed_questions(&s, &viewer, json!({})),
        ["Which pets are available?"]
    );
    assert_eq!(stored_questions(&s, &viewer), Vec::<String>::new());

    // The arguments are refused before anything is read, in the words the
    // tools used before there was anything to read.
    for (tool, arguments, message) in [
        (
            "recall_queries",
            json!({}),
            "question must be a non-empty string",
        ),
        (
            "recall_queries",
            json!({ "question": "pets", "limit": 21 }),
            "limit must be between 1 and 20",
        ),
        (
            "recall_queries",
            json!({ "question": "pets", "subject": "bob" }),
            "unknown argument",
        ),
        (
            "list_stored_queries",
            json!({ "limit": 1001 }),
            "limit must be between 1 and 1000",
        ),
        (
            "list_stored_queries",
            json!({ "source": 7 }),
            "source must be a string",
        ),
        (
            "list_stored_queries",
            json!({ "role": "viewer" }),
            "unknown argument",
        ),
    ] {
        assert_eq!(
            message_of(&call_with(&s, &alice, tool, arguments.clone())),
            message,
            "{tool} {arguments}"
        );
    }
}

#[test]
fn a_pair_whose_tool_is_unpublished_after_a_redeploy_is_not_served_and_returns() {
    let mut s = with_examples("mcp_stored_queries_redeploy");
    let alice = as_person("user", Some("alice"));
    let lookup = "Which pets were sold this week?";
    let category = "Which cats do we have?";
    stored_path(&s, "user", "alice", sold(lookup));
    stored_path(
        &s,
        "user",
        "alice",
        json!({
            "nl_query": category,
            "tool": "pets_by_category",
            "arguments": { "category": "cat" }
        }),
    );
    assert_eq!(stored_questions(&s, &alice), [category, lookup]);

    // A redeploy that no longer publishes `pets_lookup` to `user`: the pair
    // that calls it is not served — at once, without a sweep — and nothing
    // says it is there. The other pair is.
    let unpublished = SERVED_MCP.replace(
        "      - { operation: query, name: pets_lookup, description: Search pets with a filter., permissions: [user] }\n",
        "",
    );
    assert_ne!(unpublished, SERVED_MCP);
    // The hand-written example of that tool has to go with it, or the
    // deployment would not start.
    let redeploy = |s: &mut Running, mcp: &str| {
        let mut mcp = serde_yaml::from_str::<McpMetadata>(mcp).expect("mcp.yaml parses");
        mcp.mark_configured();
        s.restart_with(|metadata| metadata.mcp = mcp);
    };
    s.replace_knowledge_file("examples/sold-pets.md", None);
    redeploy(&mut s, &unpublished);
    assert_eq!(stored_questions(&s, &alice), [category]);
    // Asked word for word, it is not recalled either; the pair that still
    // proves is, for the one word it shares.
    assert_eq!(
        recalled(&s, &alice, lookup)
            .into_iter()
            .filter(|(_, source)| source == "agent")
            .collect::<Vec<_>>(),
        [(category.to_string(), "agent".to_string())]
    );
    // The row was not removed: a rollback needs it.
    assert_eq!(rows(&s), 2);

    // A redeploy that narrows what the role may read, with the tool still
    // published: the call is one the tool now refuses, and is not served.
    s.replace_knowledge_file("examples/sold-pets.md", Some(SOLD_PETS_WITH_NOTES));
    redeploy(&mut s, SERVED_MCP);
    assert_eq!(stored_questions(&s, &alice), [category, lookup]);
    s.replace_knowledge_file("examples/sold-pets.md", None);
    s.restart_with(|metadata| {
        let pet = metadata.sources[0]
            .tables
            .iter_mut()
            .find(|table| table.table.name() == "pet")
            .expect("the pet table");
        let user = pet
            .select_permissions
            .iter_mut()
            .find(|permission| permission.role == "user")
            .expect("user's select permission");
        user.permission.columns =
            serde_json::from_value(json!(["id", "name"])).expect("a column list");
    });
    assert_eq!(stored_questions(&s, &alice), [category]);

    // A redeploy in which `user` may no longer store: it is served none of
    // its pairs, and is answered as a role that never could.
    let no_store = SERVED_MCP.replace("  store_query:\n    permissions: [user]\n", "");
    assert_ne!(no_store, SERVED_MCP);
    s.restart_with(|metadata| {
        let pet = metadata.sources[0]
            .tables
            .iter_mut()
            .find(|table| table.table.name() == "pet")
            .expect("the pet table");
        let user = pet
            .select_permissions
            .iter_mut()
            .find(|permission| permission.role == "user")
            .expect("user's select permission");
        user.permission.columns = serde_json::from_value(json!("*")).expect("every column");
    });
    s.replace_knowledge_file("examples/sold-pets.md", Some(SOLD_PETS_WITH_NOTES));
    redeploy(&mut s, &no_store);
    assert_eq!(stored_questions(&s, &alice), Vec::<String>::new());
    assert_eq!(listed_questions(&s, &alice, json!({})).len(), 3);

    // Rolled back, everything it stored is served again.
    redeploy(&mut s, SERVED_MCP);
    assert_eq!(stored_questions(&s, &alice), [category, lookup]);
    assert_eq!(rows(&s), 2);
}

#[test]
fn a_read_that_fails_is_an_error_and_not_an_empty_memory() {
    let s = remembering("mcp_stored_queries_read_fails");
    let alice = as_person("user", Some("alice"));
    assert_eq!(stored_questions(&s, &alice).len(), 2);
    // The table goes away under a serving engine. An agent that was told
    // "nothing stored" would conclude there is nothing to recall.
    database(&s)
        .batch_execute("ALTER TABLE donat.stored_query RENAME TO stored_query_gone")
        .expect("take the table away");
    for (tool, arguments) in [
        (
            "recall_queries",
            json!({ "question": "Which dogs have we sold?" }),
        ),
        ("list_stored_queries", json!({})),
        ("list_stored_queries", json!({ "source": "agent" })),
    ] {
        assert_eq!(
            message_of(&call_with(&s, &alice, tool, arguments)),
            "stored queries could not be read"
        );
    }
    // What needs no read is still answered: a role that does not store, a
    // caller nobody named, and a source no stored pair has.
    assert_eq!(
        listed_questions(&s, &as_person("viewer", Some("alice")), json!({})),
        ["Which pets are available?"]
    );
    assert_eq!(
        listed_questions(&s, &as_person("user", None), json!({})).len(),
        3
    );
    assert_eq!(
        listed_questions(&s, &alice, json!({ "source": "analyst" })),
        ["Which pets have we sold?"]
    );
    database(&s)
        .batch_execute("ALTER TABLE donat.stored_query_gone RENAME TO stored_query")
        .expect("put the table back");
    assert_eq!(stored_questions(&s, &alice).len(), 2);
}

// ---------------------------------------------------------------- tenancy

const SECRET: &str = "stored-queries-conformance-secret-32b+";
const ALPHA: &str = "tenant-alpha";
const BETA: &str = "tenant-beta";

/// A token for `subject` acting as `role` in `tenant`. The claim is left out
/// entirely when there is no tenant, which is what a misconfigured mapping
/// produces.
fn token_for(role: &str, tenant: Option<&str>, subject: &str) -> Vec<(String, String)> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is past 1970")
        .as_secs();
    let mut claims = json!({
        "sub": subject,
        "iat": now,
        "exp": now + 3600,
        "roles": [role],
    });
    if let Some(tenant) = tenant {
        claims["tenant"] = json!(tenant);
    }
    let token = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .expect("signing jwt");
    vec![("Authorization".to_string(), format!("Bearer {token}"))]
}

const STORE: &[FixtureColumn] = &[
    FixtureColumn {
        name: "id",
        ty: FixtureColumnType::Text,
        nullable: false,
        primary_key: true,
    },
    FixtureColumn {
        name: "status",
        ty: FixtureColumnType::Text,
        nullable: false,
        primary_key: false,
    },
];

const PRODUCT: &[FixtureColumn] = &[
    FixtureColumn {
        name: "id",
        ty: FixtureColumnType::BigInt,
        nullable: false,
        primary_key: true,
    },
    FixtureColumn {
        name: "tenant_id",
        ty: FixtureColumnType::Text,
        nullable: false,
        primary_key: false,
    },
    FixtureColumn {
        name: "name",
        ty: FixtureColumnType::Text,
        nullable: false,
        primary_key: false,
    },
];

/// Two tenants, both served, each with products; `staff` searches them
/// through a published tool and may store.
fn tenanted(name: &str) -> Running {
    tenanted_keyed(name, ALPHA, BETA, None)
}

/// That deployment with `alpha` and `beta` as the tenants' keys and, when
/// `key_type` names one, the registry's key and the products' tenant column
/// of that Postgres type instead of text.
fn tenanted_keyed(name: &str, alpha: &str, beta: &str, key_type: Option<&str>) -> Running {
    let s = Suite::new(name)
        .env(
            "DONAT_GRAPHQL_JWT_SECRET",
            &json!({
                "type": "HS256",
                "key": SECRET,
                "claims_map": {
                    "x-donat-allowed-roles": { "path": "$.roles" },
                    "x-donat-default-role": { "path": "$.roles[0]" },
                    "x-donat-tenant-id": { "path": "$.tenant", "default": "" },
                    "x-donat-user-id": { "path": "$.sub", "default": "" }
                }
            })
            .to_string(),
        )
        .start();
    s.install_table(&TableFixture {
        name: "store",
        columns: STORE,
        rows: vec![
            vec![json!(alpha), json!("active")],
            vec![json!(beta), json!("active")],
        ],
        role: "staff",
        allow_aggregations: false,
        mutations: false,
    });
    s.install_table(&TableFixture {
        name: "product",
        columns: PRODUCT,
        rows: vec![
            vec![json!(1), json!(alpha), json!("alpha-one")],
            vec![json!(2), json!(beta), json!("beta-one")],
        ],
        role: "staff",
        allow_aggregations: false,
        mutations: false,
    });
    // Before the engine reads the catalog: the fixtures create text columns.
    if let Some(key_type) = key_type {
        database(&s)
            .batch_execute(&format!(
                "ALTER TABLE \"{schema}\".store ALTER COLUMN id TYPE {key_type} USING id::{key_type}; \
                 ALTER TABLE \"{schema}\".product ALTER COLUMN tenant_id TYPE {key_type} USING tenant_id::{key_type}",
                schema = s.schema
            ))
            .expect("retype the tenant key");
    }
    s.set_tenancy(json!({
        "source": "default",
        "variable": "X-Donat-Tenant-Id",
        "key": "tenant_id",
        "registry": {
            "table": { "schema": "{schema}", "name": "store" },
            "key": "id",
            "status": { "column": "status", "serving": ["active"] }
        },
        "keys": [{ "table": { "schema": "{schema}", "name": "store" }, "key": "id" }]
    }));
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&format!(
            "\
table_tools:
  - table: {{ schema: {schema}, name: product }}
    operations:
      - {{ operation: query, name: products_lookup, description: Search products., permissions: [staff] }}
context:
  permissions: [staff]
  store_query:
    permissions: [staff]
",
            schema = s.schema
        ))
        .expect("mcp.yaml parses"),
    );
    s
}

/// A question and the call `products_lookup` accepts from `staff`.
fn products(question: &str) -> Json {
    json!({
        "nl_query": question,
        "tool": "products_lookup",
        "arguments": { "columns": ["id", "name"], "order_by": { "id": "asc" } }
    })
}

#[test]
fn a_tenanted_store_is_kept_for_the_tenant_the_token_names() {
    let s = tenanted("mcp_stored_queries_tenants");
    let question = "Which products do we sell?";
    let in_tenant = |tenant: &str| {
        let result = store_with(
            &s,
            &token_for("staff", Some(tenant), "person-a"),
            products(question),
        );
        assert_eq!(result["isError"], json!(false), "{result}");
        result["structuredContent"]["path"]
            .as_str()
            .expect("a store returns its path")
            .to_string()
    };
    // The same person, the same role, the same question, in two tenants: two
    // pairs. Neither was told which tenant by anything but the token.
    let alpha = in_tenant(ALPHA);
    let beta = in_tenant(BETA);
    assert_ne!(alpha, beta);
    let mut owners: Vec<(String, String, String)> = pairs(&s)
        .into_iter()
        .map(|pair| (pair.path, pair.subject, pair.tenant))
        .collect();
    owners.sort();
    let mut expected = vec![
        (alpha.clone(), "person-a".to_string(), ALPHA.to_string()),
        (beta, "person-a".to_string(), BETA.to_string()),
    ];
    expected.sort();
    assert_eq!(owners, expected);
    // Storing it again in one tenant is that tenant's pair, updated.
    assert_eq!(in_tenant(ALPHA), alpha);
    assert_eq!(rows(&s), 2);
}

#[test]
fn a_tenanted_store_without_a_tenant_claim_is_refused() {
    let s = tenanted("mcp_stored_queries_no_tenant");
    let result = store_with(
        &s,
        &token_for("staff", None, "person-a"),
        products("Which products do we sell?"),
    );
    assert_eq!(
        message_of(&result),
        "this deployment is tenanted and the request carries no x-donat-tenant-id. A tenant is read from a verified token and from nothing else."
    );
    // Nor does an argument or a header stand in for the claim.
    let mut headers = token_for("staff", None, "person-a");
    headers.push(("X-Donat-Tenant-Id".to_string(), ALPHA.to_string()));
    let result = store_with(&s, &headers, products("Which products do we sell?"));
    assert_eq!(
        message_of(&result),
        "this deployment is tenanted and the request carries no x-donat-tenant-id. A tenant is read from a verified token and from nothing else."
    );
    assert_eq!(rows(&s), 0);
}

#[test]
fn a_suspended_tenant_stores_nothing_and_recalls_no_pair() {
    let s = tenanted("mcp_stored_queries_suspended");
    let question = "Which products do we sell?";
    // While it is served, the tenant stores.
    let result = store_with(
        &s,
        &token_for("staff", Some(BETA), "person-b"),
        products(question),
    );
    assert_eq!(result["isError"], json!(false), "{result}");
    assert_eq!(rows(&s), 1);

    database(&s)
        .execute(
            &format!(
                "UPDATE {}.store SET status = 'suspended' WHERE id = $1",
                s.schema
            ),
            &[&BETA],
        )
        .expect("suspend the tenant");

    // Suspended, it stores nothing: not a new question, and not a new call
    // for the one it holds.
    for arguments in [
        products("Which products are new?"),
        json!({
            "nl_query": question,
            "tool": "products_lookup",
            "arguments": { "columns": ["id"] }
        }),
    ] {
        let result = store_with(&s, &token_for("staff", Some(BETA), "person-b"), arguments);
        assert_eq!(
            message_of(&result),
            "nothing was stored: your tenant is not being served"
        );
    }
    // A tenant the registry has never heard of is not served either.
    let result = store_with(
        &s,
        &token_for("staff", Some("tenant-gamma"), "person-c"),
        products(question),
    );
    assert_eq!(
        message_of(&result),
        "nothing was stored: your tenant is not being served"
    );
    let kept = pairs(&s);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(
        kept[0].arguments,
        json!({ "columns": ["id", "name"], "order_by": { "id": "asc" } })
    );
    assert!(!kept[0].superseded);

    // Nor is it read what it stored while it was served: a suspended
    // tenant's pairs go quiet, as every read of a suspended tenant does.
    assert_eq!(
        stored_questions(&s, &token_for("staff", Some(BETA), "person-b")),
        Vec::<String>::new()
    );

    // The other tenant is unaffected.
    let result = store_with(
        &s,
        &token_for("staff", Some(ALPHA), "person-a"),
        products(question),
    );
    assert_eq!(result["isError"], json!(false), "{result}");
    assert_eq!(
        stored_questions(&s, &token_for("staff", Some(ALPHA), "person-a")),
        [question]
    );

    // Served again, the tenant is read what it stored before.
    database(&s)
        .execute(
            &format!(
                "UPDATE {}.store SET status = 'active' WHERE id = $1",
                s.schema
            ),
            &[&BETA],
        )
        .expect("serve the tenant again");
    assert_eq!(
        stored_questions(&s, &token_for("staff", Some(BETA), "person-b")),
        [question]
    );
}

#[test]
fn another_tenant_does_not_see_my_pair() {
    let s = tenanted("mcp_stored_queries_other_tenant");
    let question = "Which products do we sell?";
    let result = store_with(
        &s,
        &token_for("staff", Some(ALPHA), "person-a"),
        products(question),
    );
    assert_eq!(result["isError"], json!(false), "{result}");

    // The same person, in the same role, with the same question — in the
    // other tenant. The pair is not theirs there.
    let elsewhere = token_for("staff", Some(BETA), "person-a");
    assert_eq!(stored_questions(&s, &elsewhere), Vec::<String>::new());
    let recalled = structured(
        &s,
        &elsewhere,
        "recall_queries",
        json!({ "question": question }),
    );
    assert_eq!(recalled, json!({ "matches": [] }));

    // Where it was stored, it is recalled, and says whose kind it is.
    let here = token_for("staff", Some(ALPHA), "person-a");
    let recalled = structured(&s, &here, "recall_queries", json!({ "question": question }));
    let matches = recalled["matches"].as_array().expect("matches");
    assert_eq!(matches.len(), 1, "{recalled}");
    assert_eq!(matches[0]["nl_query"], json!(question));
    assert_eq!(matches[0]["source"], json!("agent"));
    assert_eq!(matches[0]["tool"], json!("products_lookup"));

    // A token with no tenant claim has no pair to be read: it could not have
    // stored one. It is answered from what the deployment declared — here,
    // nothing — and never from another tenant's rows.
    let nowhere = token_for("staff", None, "person-a");
    assert_eq!(stored_questions(&s, &nowhere), Vec::<String>::new());
    // Nor does a header stand in for the claim.
    let mut claimed = token_for("staff", None, "person-a");
    claimed.push(("X-Donat-Tenant-Id".to_string(), ALPHA.to_string()));
    assert_eq!(stored_questions(&s, &claimed), Vec::<String>::new());
}

// -------------------------------------------------------------- lifecycle

/// Run a deploy-time command of the engine binary against the suite: its
/// metadata directory and its database. Returns whether it succeeded and
/// everything it printed.
fn donat(s: &Running, args: &[&str]) -> (bool, String) {
    let output = Command::new(engine_binary())
        .args(args)
        .arg("--metadata-dir")
        .arg(s.metadata_dir())
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_DATABASE_URL", s.db_url())
        .output()
        .expect("run donat");
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), combined)
}

/// What a command that must succeed printed.
#[track_caller]
fn donat_ok(s: &Running, args: &[&str]) -> String {
    let (ok, output) = donat(s, args);
    assert!(ok, "donat {args:?} failed:\n{output}");
    output
}

/// What a command that must be refused printed.
#[track_caller]
fn donat_refused(s: &Running, args: &[&str]) -> String {
    let (ok, output) = donat(s, args);
    assert!(!ok, "donat {args:?} unexpectedly succeeded:\n{output}");
    output
}

/// The id of a seeded row: every one ends in its number.
fn seeded(number: u32) -> String {
    format!("00000000-0000-8000-8000-{number:012}")
}

/// The ids of every row the table holds, in id order.
fn ids(s: &Running) -> Vec<String> {
    database(s)
        .query("SELECT id::text FROM donat.stored_query ORDER BY id", &[])
        .expect("read the ids")
        .into_iter()
        .map(|row| row.get(0))
        .collect()
}

#[test]
fn the_sweep_removes_expired_pairs() {
    let s = Suite::new("mcp_stored_queries_sweep")
        .env("DONAT_STORED_QUERY_SWEEP_SECONDS", "1")
        .start();
    s.setup_v1q(&format!("{STORED}/setup.yaml"));
    s.set_mcp_metadata(serde_yaml::from_str::<McpMetadata>(SERVED_MCP).expect("mcp.yaml parses"));

    // Before the engine starts: rows that have outlived their use, and rows
    // that have not. Every id ends in its number.
    //   1  live                                         stays
    //   2  the call 1 replaced, superseded              stays
    //   3  an earlier superseded call of 1's question   goes: one version back
    //   4  live, expired a minute ago                   goes
    //   5  superseded, expired                          goes
    //   6  superseded, its live pair gone (evicted)     goes
    //   7  another person's live pair                   stays
    database(&s)
        .batch_execute(
        "INSERT INTO donat.stored_query
           (id, role, subject, tenant, question, tool, arguments,
            created_at, stored_at, expires_at, superseded_at)
         VALUES
           ('00000000-0000-8000-8000-000000000001', 'user', 'alice', '', 'Kept?', 'pets_lookup', '{}',
            now() - interval '9 days', now() - interval '1 day', now() + interval '89 days', NULL),
           ('00000000-0000-8000-8000-000000000002', 'user', 'alice', '', 'Kept?', 'pets_lookup', '{\"limit\": 2}',
            now() - interval '9 days', now() - interval '5 days', now() + interval '85 days', now() - interval '1 day'),
           ('00000000-0000-8000-8000-000000000003', 'user', 'alice', '', 'Kept?', 'pets_lookup', '{\"limit\": 3}',
            now() - interval '9 days', now() - interval '9 days', now() + interval '81 days', now() - interval '5 days'),
           ('00000000-0000-8000-8000-000000000004', 'user', 'alice', '', 'Expired?', 'pets_lookup', '{}',
            now() - interval '91 days', now() - interval '90 days', now() - interval '1 minute', NULL),
           ('00000000-0000-8000-8000-000000000005', 'user', 'alice', '', 'Expired?', 'pets_lookup', '{\"limit\": 5}',
            now() - interval '91 days', now() - interval '91 days', now() - interval '1 day', now() - interval '90 days'),
           ('00000000-0000-8000-8000-000000000006', 'user', 'alice', '', 'Evicted?', 'pets_lookup', '{\"limit\": 6}',
            now() - interval '9 days', now() - interval '9 days', now() + interval '81 days', now() - interval '2 days'),
           ('00000000-0000-8000-8000-000000000007', 'user', 'bob', '', 'Kept?', 'pets_lookup', '{}',
            now() - interval '1 day', now() - interval '1 day', now() + interval '89 days', NULL);",
        )
        .expect("seed the table");
    // The event the test waits on: a pass that removed something says so.
    let mut removals = Removals::watch(&s);

    // The first request starts the engine, and the engine sweeps as it
    // starts. Reads never waited for it: the expired pair was not served.
    assert_eq!(
        stored_questions(&s, &as_person("user", Some("alice"))),
        ["Kept?"]
    );
    removals.until_only(&s, &[1, 2, 7], "the first pass");

    // The sweep keeps running. The engine was started once, above, and is
    // not started again: a pair that expires now can only go on a pass made
    // on the interval — a second apart here — and what is still in use
    // stays. (That a pass is made as the engine starts, with no interval to
    // wait for, is `the_sweep_runs_as_the_engine_starts`.)
    database(&s)
        .execute(
            "UPDATE donat.stored_query SET expires_at = now() - interval '1 second' WHERE id = $1::text::uuid",
            &[&seeded(7)],
        )
        .expect("expire bob's pair");
    removals.until_only(&s, &[1, 2], "a later pass");
    assert_eq!(
        stored_questions(&s, &as_person("user", Some("alice"))),
        ["Kept?"]
    );
}

#[test]
fn memory_list_prints_no_arguments_by_default() {
    let s = remembering("mcp_stored_queries_cli_list");
    let _held = expired_pair_held(&s);
    let listed = donat_ok(&s, &["memory", "list", "--source", "default"]);
    // The live pairs, expired or not, the most recently stored first; the
    // superseded call is not among them.
    let position = |number: u32| {
        listed
            .find(&seeded(number))
            .unwrap_or_else(|| panic!("pair {number} is listed:\n{listed}"))
    };
    for recent in [2, 5, 6, 7, 11, 21] {
        assert!(position(recent) < position(1), "{listed}");
    }
    assert!(position(1) < position(3), "{listed}");
    assert!(!listed.contains(&seeded(4)), "{listed}");
    assert!(listed.contains("Showing 1-8 of 8 pairs."), "{listed}");
    // Whose each is, what it asks and what it calls.
    for expected in [
        "role       user",
        "role       viewer",
        "subject    alice",
        "subject    bob",
        "question   Which dogs have we sold?",
        "tool       pets_lookup",
        "stored     ",
        "expires    ",
    ] {
        assert!(listed.contains(expected), "{expected}\n---\n{listed}");
    }
    // What a call was made with may be a person's data: it is not printed
    // unless it is asked for.
    for argument in ["order_item_id", "\"category\"", "_eq", "arguments"] {
        assert!(!listed.contains(argument), "{argument}\n---\n{listed}");
    }
    let with_arguments = donat_ok(
        &s,
        &["memory", "list", "--source", "default", "--with-arguments"],
    );
    assert!(
        with_arguments.contains(r#"arguments  {"category":"cat"}"#),
        "{with_arguments}"
    );

    // With the superseded calls, which no tool serves.
    let all = donat_ok(
        &s,
        &[
            "memory",
            "list",
            "--source",
            "default",
            "--include-superseded",
        ],
    );
    assert!(all.contains(&seeded(4)), "{all}");
    assert!(all.contains("superseded "), "{all}");
    assert!(all.contains("Showing 1-9 of 9 pairs."), "{all}");

    // By person, by role, by page.
    let bobs = donat_ok(
        &s,
        &["memory", "list", "--source", "default", "--subject", "bob"],
    );
    assert!(bobs.contains(&seeded(11)), "{bobs}");
    assert!(!bobs.contains("alice"), "{bobs}");
    assert!(bobs.contains("Showing 1-1 of 1 pairs."), "{bobs}");
    let viewers = donat_ok(
        &s,
        &["memory", "list", "--source", "default", "--role", "viewer"],
    );
    assert!(viewers.contains(&seeded(21)), "{viewers}");
    assert!(viewers.contains("Showing 1-1 of 1 pairs."), "{viewers}");
    let page = donat_ok(
        &s,
        &[
            "memory", "list", "--source", "default", "--limit", "2", "--offset", "6",
        ],
    );
    assert!(page.contains(&seeded(1)), "{page}");
    assert!(page.contains(&seeded(3)), "{page}");
    assert!(page.contains("Showing 7-8 of 8 pairs."), "{page}");
    let nobody = donat_ok(
        &s,
        &[
            "memory",
            "list",
            "--source",
            "default",
            "--subject",
            "carol",
        ],
    );
    assert!(nobody.contains("No pairs found."), "{nobody}");
    let elsewhere = donat_ok(
        &s,
        &[
            "memory",
            "list",
            "--source",
            "default",
            "--tenant",
            "tenant-alpha",
        ],
    );
    assert!(elsewhere.contains("No pairs found."), "{elsewhere}");

    // Listing read: nothing changed.
    assert_eq!(rows(&s), 9);
}

#[test]
fn memory_forget_by_subject_requires_confirmation_and_erases_every_role() {
    let s = remembering("mcp_stored_queries_cli_forget");
    // The engine sweeps the expired pair as it starts; whether it has by now
    // is not this test's business, so the pair is gone either way.
    database(&s)
        .execute(
            "DELETE FROM donat.stored_query WHERE id = $1::text::uuid",
            &[&seeded(3)],
        )
        .expect("remove the expired pair");
    let alice = as_person("user", Some("alice"));
    assert_eq!(stored_questions(&s, &alice).len(), 2);
    assert_eq!(rows(&s), 8);

    // What to forget has to be named, one way or the other.
    let unnamed = donat_refused(&s, &["memory", "forget", "--source", "default"]);
    assert!(
        unnamed.contains(
            "name what to forget: --id <uuid>, as often as needed, --subject <id> --confirm <id>, or --expired"
        ),
        "{unnamed}"
    );
    let both = donat_refused(
        &s,
        &[
            "memory",
            "forget",
            "--source",
            "default",
            "--id",
            &seeded(11),
            "--subject",
            "bob",
            "--confirm",
            "bob",
        ],
    );
    assert!(
        both.contains("--id forgets pairs, --subject forgets a person and --expired forgets what expired: pass one of them"),
        "{both}"
    );

    // A person is erased only when the command says who twice.
    let confirm = "`--confirm` has to repeat the subject. A flag that is merely present is a flag that gets pasted.";
    for arguments in [
        vec![
            "memory",
            "forget",
            "--source",
            "default",
            "--subject",
            "alice",
        ],
        vec![
            "memory",
            "forget",
            "--source",
            "default",
            "--subject",
            "alice",
            "--confirm",
            "bob",
        ],
    ] {
        let refused = donat_refused(&s, &arguments);
        assert!(refused.contains(confirm), "{refused}");
    }
    assert_eq!(rows(&s), 8);

    // By id: the pair, and the call it replaced — a forgotten pair leaves no
    // earlier version of itself behind.
    let forgot = donat_ok(
        &s,
        &[
            "memory",
            "forget",
            "--source",
            "default",
            "--id",
            &seeded(1),
        ],
    );
    assert!(forgot.contains("Forgot 2 pair(s)."), "{forgot}");
    assert!(!ids(&s).contains(&seeded(1)) && !ids(&s).contains(&seeded(4)));
    // Several at once; an id the table does not hold is nobody's pair.
    let forgot = donat_ok(
        &s,
        &[
            "memory",
            "forget",
            "--source",
            "default",
            "--id",
            &seeded(5),
            "--id",
            &seeded(6),
            "--id",
            &seeded(99),
        ],
    );
    assert!(forgot.contains("Forgot 2 pair(s)."), "{forgot}");
    assert_eq!(rows(&s), 4);
    // The serving engine reads the table on every call: what was forgotten is
    // not recalled.
    assert_eq!(stored_questions(&s, &alice), ["How many cats are pending?"]);

    // By person: every row of that subject, whatever the role — `alice`
    // stored as `user` and as `viewer` — and nobody else's.
    let forgot = donat_ok(
        &s,
        &[
            "memory",
            "forget",
            "--source",
            "default",
            "--subject",
            "alice",
            "--confirm",
            "alice",
        ],
    );
    assert!(forgot.contains("Forgot 3 pair(s)."), "{forgot}");
    assert_eq!(ids(&s), [seeded(11)]);
    assert_eq!(stored_questions(&s, &alice), Vec::<String>::new());
    assert_eq!(
        stored_questions(&s, &as_person("user", Some("bob"))),
        ["Which dogs did we sell last?"]
    );
    let forgot = donat_ok(
        &s,
        &[
            "memory",
            "forget",
            "--source",
            "default",
            "--subject",
            "alice",
            "--confirm",
            "alice",
        ],
    );
    assert!(forgot.contains("Forgot 0 pair(s)."), "{forgot}");
}

/// An example an analyst wrote, in a file named as a dump would name it: the
/// question a staff agent will also store, answered for two roles.
const BUYABLE_PETS: &str = "\
---
question: Which pets can I buy?
tool: pets_available
arguments:
  limit: 2
roles: [user, viewer]
source: analyst
---
Only the first two: the shop window holds two.
";

/// What the loader says of a file a dump wrote and nobody has reviewed.
const UNREVIEWED: &str = "source `stored query` marks a file `donat memory dump` wrote from what an agent stored, and nobody has reviewed it: read the question and the call, and when they are what you would have written, set a source of your own";

/// Do what a reviewer does to every file a dump wrote under `dir`: read it,
/// and put their own source where the dump's marker was.
fn review_dumped_files(dir: &Path) -> Vec<String> {
    let mut reviewed = Vec::new();
    for name in file_names(dir) {
        let path = dir.join(&name);
        let text = std::fs::read_to_string(&path).expect("read a file");
        if text.contains("\nsource: stored query\n") {
            std::fs::write(
                &path,
                text.replace("\nsource: stored query\n", "\nsource: reviewed\n"),
            )
            .expect("set the reviewer's source");
            reviewed.push(name);
        }
    }
    reviewed
}

#[test]
fn memory_dump_writes_example_files_that_load_once_reviewed() {
    let s = with_examples("mcp_stored_queries_cli_dump");
    s.add_knowledge_file("examples/which-pets-can-i-buy.md", BUYABLE_PETS);
    let weekly = "Which pets were sold this week?";
    let mut tagged = sold(weekly);
    tagged["tags"] = json!("weekly, sales");
    stored_path(&s, "user", "alice", tagged);
    stored_path(
        &s,
        "user",
        "alice",
        json!({ "nl_query": "Dogs?", "tool": "pets_by_category", "arguments": { "category": "dog" } }),
    );
    // The question an analyst already answered, with another call.
    stored_path(
        &s,
        "user",
        "alice",
        json!({ "nl_query": "Which pets can I buy?", "tool": "pets_available", "arguments": { "limit": 5 } }),
    );
    // The same question with the same call, from another person: one example.
    stored_path(&s, "user", "bob", sold(weekly));
    stored_path(
        &s,
        "user",
        "bob",
        json!({ "nl_query": "???", "tool": "pets_available", "arguments": {} }),
    );
    let dump_to = |out: &Path, more: &[&str]| {
        let mut arguments = vec!["memory", "dump", "--source", "default", "--out"];
        arguments.push(out.to_str().expect("a UTF-8 path"));
        arguments.extend_from_slice(more);
        donat_ok(&s, &arguments)
    };

    // First into a directory of its own, where a reviewer reads them.
    let review = std::env::temp_dir().join(format!("donat_memory_dump_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&review);
    let dumped = dump_to(&review, &[]);
    assert!(
        dumped.contains(&format!("Dumped 5 pair(s) to {}", review.display())),
        "{dumped}"
    );
    // A question is its file's name; one with no letter or digit is `query`.
    assert_eq!(
        file_names(&review),
        [
            "dogs.md",
            "query.md",
            "which-pets-can-i-buy.md",
            "which-pets-were-sold-this-week.md",
        ]
    );
    let weekly_file = review.join("which-pets-were-sold-this-week.md");
    assert_eq!(
        std::fs::read_to_string(&weekly_file).expect("read the dumped file"),
        "\
---
question: Which pets were sold this week?
tool: pets_lookup
arguments:
  where:
    status:
      _eq: sold
roles:
- user
tags:
- weekly
- sales
source: stored query
---
"
    );
    // Nothing a file says is about the person or the tenant.
    for name in file_names(&review) {
        let text = std::fs::read_to_string(review.join(&name)).expect("read a file");
        assert!(
            !text.contains("alice") && !text.contains("bob"),
            "{name}:\n{text}"
        );
    }

    // The reviewer adds a note and has not finished; the question is stored
    // again with another call; the next dump rewrites the file the dump
    // wrote — it still carries the dump's marker — and keeps the note.
    std::fs::write(
        &weekly_file,
        format!(
            "{}\nChecked against the till report.\n",
            std::fs::read_to_string(&weekly_file).expect("read the dumped file")
        ),
    )
    .expect("add a note");
    let mut newer = sold(weekly);
    newer["arguments"] = json!({ "where": { "status": { "_eq": "sold" } }, "limit": 7 });
    stored_path(&s, "user", "alice", newer);
    let dumped = dump_to(&review, &[]);
    // Two calls for one question now: Bob's and Alice's newer one. The one
    // stored last is written, and the dump says there were two.
    assert!(
        dumped.contains(
            "`Which pets were sold this week?` was stored with 2 different calls; the most recently stored is written"
        ),
        "{dumped}"
    );
    assert_eq!(file_names(&review).len(), 4, "no file was added");
    assert_eq!(
        std::fs::read_to_string(&weekly_file).expect("read the dumped file"),
        "\
---
question: Which pets were sold this week?
tool: pets_lookup
arguments:
  limit: 7
  where:
    status:
      _eq: sold
roles:
- user
source: stored query
---

Checked against the till report.
"
    );

    // One person's pairs, somewhere else; and nobody's.
    let bobs = std::env::temp_dir().join(format!("donat_memory_dump_bob_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&bobs);
    let dumped = dump_to(&bobs, &["--subject", "bob"]);
    assert!(dumped.contains("Dumped 2 pair(s) to "), "{dumped}");
    assert_eq!(
        file_names(&bobs),
        ["query.md", "which-pets-were-sold-this-week.md"]
    );
    let nothing = dump_to(&bobs, &["--subject", "carol"]);
    assert!(nothing.contains("No pairs to dump."), "{nothing}");

    // Then into the deployment's own examples, beside what an analyst wrote.
    let out = s.metadata_dir().join("knowledge/examples");
    assert_eq!(
        file_names(&out),
        [
            "available-pets.md",
            "dogs.md",
            "sold-pets.md",
            "which-pets-can-i-buy.md"
        ]
    );
    let dumped = dump_to(&out, &[]);
    // A name an analyst's file already has is not taken from it — not for
    // another question, and not for the same one.
    assert_eq!(
        file_names(&out),
        [
            "available-pets.md",
            "dogs-2.md",
            "dogs.md",
            "query.md",
            "sold-pets.md",
            "which-pets-can-i-buy-2.md",
            "which-pets-can-i-buy.md",
            "which-pets-were-sold-this-week.md",
        ]
    );
    assert_eq!(
        std::fs::read_to_string(out.join("dogs.md")).expect("read the analyst's file"),
        DOGS,
        "an analyst's file is not rewritten for another question"
    );
    // The analyst's answer to the question the agent also stored is as the
    // analyst left it, byte for byte: its call, its two roles, its notes.
    // The agent's call is beside it, and the command says so.
    assert_eq!(
        std::fs::read_to_string(out.join("which-pets-can-i-buy.md"))
            .expect("read the analyst's file"),
        BUYABLE_PETS,
        "an analyst's file was rewritten by a dump"
    );
    assert_eq!(
        std::fs::read_to_string(out.join("which-pets-can-i-buy-2.md"))
            .expect("read the dumped file"),
        "\
---
question: Which pets can I buy?
tool: pets_available
arguments:
  limit: 5
roles:
- user
source: stored query
---
"
    );
    assert!(
        dumped.contains(
            "`Which pets can I buy?` is already asked by which-pets-can-i-buy.md, which a person wrote or reviewed; the stored call is written beside it as which-pets-can-i-buy-2.md"
        ),
        "{dumped}"
    );

    // What was dumped is an agent's call nobody has read. The deployment
    // does not load with it as it is — the first unreviewed file is named —
    // and so nothing can be done with the directory until it has been
    // reviewed: not a start, not a validate, not another dump.
    let unreviewed = format!(
        "invalid knowledge file {}: {UNREVIEWED}",
        out.join("dogs-2.md").display()
    );
    let (ok, output) = validate_against(&s.metadata_dir(), s.db_url());
    assert!(!ok, "a dump nobody reviewed validated:\n{output}");
    assert!(output.contains(&unreviewed), "{unreviewed}\n---\n{output}");
    let again = donat_refused(
        &s,
        &[
            "memory",
            "dump",
            "--source",
            "default",
            "--out",
            out.to_str().expect("a UTF-8 path"),
        ],
    );
    assert!(again.contains(&unreviewed), "{unreviewed}\n---\n{again}");

    // The review: every dumped file read, and given a source of the
    // reviewer's own. Now each is an ordinary example, proven for the role
    // it names like any an analyst wrote, and the deployment validates.
    assert_eq!(
        review_dumped_files(&out),
        [
            "dogs-2.md",
            "query.md",
            "which-pets-can-i-buy-2.md",
            "which-pets-were-sold-this-week.md"
        ]
    );
    let (ok, output) = validate_against(&s.metadata_dir(), s.db_url());
    assert!(ok, "the reviewed examples must validate:\n{output}");

    // Dumped again, nothing changes: every stored call is already an
    // example a person stands behind, and a reviewed file is a person's.
    let reviewed: Vec<(String, String)> = file_names(&out)
        .into_iter()
        .map(|name| {
            let text = std::fs::read_to_string(out.join(&name)).expect("read a file");
            (name, text)
        })
        .collect();
    let dumped = dump_to(&out, &[]);
    assert!(
        dumped.contains(
            "`Which pets can I buy?` is already an example with the same call in which-pets-can-i-buy-2.md; nothing is written for it"
        ),
        "{dumped}"
    );
    for (name, text) in &reviewed {
        assert_eq!(
            &std::fs::read_to_string(out.join(name)).expect("read a file"),
            text,
            "{name} changed"
        );
    }
    assert_eq!(file_names(&out).len(), 8, "no file was added");

    // A reviewed file is not rewritten either when the agent stores another
    // call for its question: the new call goes beside it, unreviewed, and
    // the directory is one that does not load again.
    let mut newest = sold(weekly);
    newest["arguments"] = json!({ "where": { "status": { "_eq": "sold" } }, "limit": 9 });
    stored_path(&s, "user", "alice", newest);
    let dumped = dump_to(&out, &[]);
    assert!(
        dumped.contains(
            "`Which pets were sold this week?` is already asked by which-pets-were-sold-this-week.md, which a person wrote or reviewed; the stored call is written beside it as which-pets-were-sold-this-week-2.md"
        ),
        "{dumped}"
    );
    let beside = std::fs::read_to_string(out.join("which-pets-were-sold-this-week-2.md"))
        .expect("read the file written beside the reviewed one");
    assert!(
        beside.contains("limit: 9") && beside.contains("source: stored query"),
        "{beside}"
    );
    assert!(
        std::fs::read_to_string(out.join("which-pets-were-sold-this-week.md"))
            .expect("read the reviewed file")
            .contains("limit: 7"),
        "the reviewed file was rewritten"
    );
    let (ok, output) = validate_against(&s.metadata_dir(), s.db_url());
    assert!(!ok, "a dump nobody reviewed validated:\n{output}");
    assert!(output.contains(UNREVIEWED), "{output}");

    // A dump shares nothing by itself: the engine serves what it was started
    // on, and Bob is still not shown Alice's pair.
    assert_eq!(
        stored_questions(&s, &as_person("user", Some("bob"))),
        ["???", weekly]
    );
}

/// The names of the files in `dir`, sorted.
fn file_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("read the directory")
        .map(|entry| {
            entry
                .expect("a directory entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// Two tenants that have each stored a pair, and stored one of them twice so
/// that a superseded call is kept: `tenant-beta` is then suspended, as a
/// tenant is before it is removed.
fn two_tenants_with_pairs(name: &str) -> Running {
    let s = tenanted(name);
    let question = "Which products do we sell?";
    for (tenant, person) in [(ALPHA, "person-a"), (BETA, "person-b")] {
        let headers = token_for("staff", Some(tenant), person);
        let result = store_with(&s, &headers, products(question));
        assert_eq!(result["isError"], json!(false), "{result}");
        let result = store_with(
            &s,
            &headers,
            json!({
                "nl_query": question,
                "tool": "products_lookup",
                "arguments": { "columns": ["id"] }
            }),
        );
        assert_eq!(result["isError"], json!(false), "{result}");
    }
    assert_eq!(rows(&s), 4);
    database(&s)
        .execute(
            &format!(
                "UPDATE {}.store SET status = 'suspended' WHERE id = $1",
                s.schema
            ),
            &[&BETA],
        )
        .expect("suspend the tenant");
    s
}

/// How many rows the table holds for each tenant.
fn rows_by_tenant(s: &Running) -> Vec<(String, i64)> {
    database(s)
        .query(
            "SELECT tenant, count(*) FROM donat.stored_query GROUP BY tenant ORDER BY tenant",
            &[],
        )
        .expect("count the stored queries by tenant")
        .into_iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect()
}

#[test]
fn tenancy_erase_removes_the_tenants_stored_queries() {
    let s = two_tenants_with_pairs("mcp_stored_queries_erase");
    let erased = donat_ok(
        &s,
        &["tenancy", "erase", "--tenant", BETA, "--confirm", BETA],
    );
    // Said like a table's rows, and counted with them: the pair and the call
    // it replaced.
    let line = erased
        .lines()
        .find(|line| line.contains("donat.stored_query"))
        .unwrap_or_else(|| panic!("the stored queries are reported:\n{erased}"));
    assert_eq!(line.split_whitespace().last(), Some("2"), "{erased}");
    assert_eq!(rows_by_tenant(&s), [(ALPHA.to_string(), 2)]);
    // The other tenant still recalls what it stored.
    assert_eq!(
        stored_questions(&s, &token_for("staff", Some(ALPHA), "person-a")),
        ["Which products do we sell?"]
    );
}

#[test]
fn tenancy_export_writes_them() {
    let s = two_tenants_with_pairs("mcp_stored_queries_export");
    let out = std::env::temp_dir().join(format!("donat_tenancy_export_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    donat_ok(
        &s,
        &[
            "tenancy",
            "export",
            "--tenant",
            BETA,
            "--out",
            out.to_str().expect("a UTF-8 path"),
        ],
    );
    let exported: Json = serde_json::from_str(
        &std::fs::read_to_string(out.join("donat.stored_query.json"))
            .expect("the stored queries are exported beside the tables"),
    )
    .expect("the export is JSON");
    let exported = exported.as_array().expect("a list of rows");
    // The live pair and the superseded call, of this tenant and no other.
    assert_eq!(exported.len(), 2, "{exported:?}");
    for row in exported {
        assert_eq!(row["tenant"], json!(BETA));
        assert_eq!(row["subject"], json!("person-b"));
        assert_eq!(row["question"], json!("Which products do we sell?"));
    }
    assert_eq!(
        exported
            .iter()
            .filter(|row| row["superseded_at"].is_null())
            .count(),
        1
    );
    // Exporting read: nothing was removed.
    assert_eq!(rows(&s), 4);

    // A tenant that stored nothing gets no file for it.
    let empty =
        std::env::temp_dir().join(format!("donat_tenancy_export_none_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&empty);
    donat_ok(
        &s,
        &[
            "tenancy",
            "export",
            "--tenant",
            "tenant-gamma",
            "--out",
            empty.to_str().expect("a UTF-8 path"),
        ],
    );
    assert!(!empty.join("donat.stored_query.json").exists());
}

// --------------------------------------------------------------- hardening

const NUMBERED_STORE: &[FixtureColumn] = &[
    FixtureColumn {
        name: "id",
        ty: FixtureColumnType::BigInt,
        nullable: false,
        primary_key: true,
    },
    FixtureColumn {
        name: "status",
        ty: FixtureColumnType::Text,
        nullable: false,
        primary_key: false,
    },
];

const NUMBERED_PRODUCT: &[FixtureColumn] = &[
    FixtureColumn {
        name: "id",
        ty: FixtureColumnType::BigInt,
        nullable: false,
        primary_key: true,
    },
    FixtureColumn {
        name: "tenant_id",
        ty: FixtureColumnType::BigInt,
        nullable: false,
        primary_key: false,
    },
    FixtureColumn {
        name: "name",
        ty: FixtureColumnType::Text,
        nullable: false,
        primary_key: false,
    },
];

#[test]
fn a_tenant_claim_that_is_not_a_registry_key_stores_and_recalls_nothing() {
    // The registry's key is a number here, where a claim is always text: the
    // statement compares the claim cast to the key's type. Tenant 1 is
    // served.
    let s = Suite::new("mcp_stored_queries_numbered")
        .env(
            "DONAT_GRAPHQL_JWT_SECRET",
            &json!({
                "type": "HS256",
                "key": SECRET,
                "claims_map": {
                    "x-donat-allowed-roles": { "path": "$.roles" },
                    "x-donat-default-role": { "path": "$.roles[0]" },
                    "x-donat-tenant-id": { "path": "$.tenant", "default": "" },
                    "x-donat-user-id": { "path": "$.sub", "default": "" }
                }
            })
            .to_string(),
        )
        .start();
    s.install_table(&TableFixture {
        name: "store",
        columns: NUMBERED_STORE,
        rows: vec![
            vec![json!(1), json!("active")],
            vec![json!(2), json!("suspended")],
        ],
        role: "staff",
        allow_aggregations: false,
        mutations: false,
    });
    s.install_table(&TableFixture {
        name: "product",
        columns: NUMBERED_PRODUCT,
        rows: vec![vec![json!(1), json!(1), json!("one")]],
        role: "staff",
        allow_aggregations: false,
        mutations: false,
    });
    s.set_tenancy(json!({
        "source": "default",
        "variable": "X-Donat-Tenant-Id",
        "key": "tenant_id",
        "registry": {
            "table": { "schema": "{schema}", "name": "store" },
            "key": "id",
            "status": { "column": "status", "serving": ["active"] }
        },
        "keys": [{ "table": { "schema": "{schema}", "name": "store" }, "key": "id" }]
    }));
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&format!(
            "\
table_tools:
  - table: {{ schema: {schema}, name: product }}
    operations:
      - {{ operation: query, name: products_lookup, description: Search products., permissions: [staff] }}
context:
  permissions: [staff]
  store_query:
    permissions: [staff]
",
            schema = s.schema
        ))
        .expect("mcp.yaml parses"),
    );
    let question = "Which products do we sell?";

    // A claim that is a key of the registry, in a serving status: stored
    // under the key as the registry spells it, and read back.
    let served = token_for("staff", Some("1"), "person-a");
    let result = store_with(&s, &served, products(question));
    assert_eq!(result["isError"], json!(false), "{result}");
    assert_eq!(stored_questions(&s, &served), [question]);
    let kept = pairs(&s);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].tenant, "1");
    // The same number written another way is the same key, so the same
    // tenant and the same pair: nothing is kept under `+01` or ` 1 `.
    for spelled in ["+01", " 1 ", "001"] {
        let same = token_for("staff", Some(spelled), "person-a");
        let again = store_with(&s, &same, products(question));
        assert_eq!(
            again["structuredContent"]["path"], result["structuredContent"]["path"],
            "{spelled:?}: {again}"
        );
        assert_eq!(stored_questions(&s, &same), [question], "{spelled:?}");
    }
    let kept = pairs(&s);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].tenant, "1");

    // A key the registry holds in another status: not served.
    let suspended = token_for("staff", Some("2"), "person-b");
    assert_eq!(
        message_of(&store_with(&s, &suspended, products(question))),
        "nothing was stored: your tenant is not being served"
    );
    assert_eq!(stored_questions(&s, &suspended), Vec::<String>::new());

    // A claim that cannot be a key at all. The comparison fails in the
    // database; the caller is told the store failed and the read failed, in
    // the engine's words and none of the database's, and nothing is written
    // — least of all under a tenant that does not exist.
    for claim in ["tenant-alpha", "1 or 1=1", "1; drop table x", "1.5"] {
        let malformed = token_for("staff", Some(claim), "person-c");
        assert_eq!(
            message_of(&store_with(&s, &malformed, products(question))),
            "the query could not be stored",
            "{claim}"
        );
        for (tool, arguments) in [
            ("recall_queries", json!({ "question": question })),
            ("list_stored_queries", json!({})),
        ] {
            assert_eq!(
                message_of(&call_with(&s, &malformed, tool, arguments)),
                "stored queries could not be read",
                "{claim} {tool}"
            );
        }
    }
    assert_eq!(rows(&s), 1);
    // The tenant that is served was not disturbed by any of it.
    assert_eq!(stored_questions(&s, &served), [question]);
}

#[test]
fn memory_commands_need_the_engine_migrations() {
    // A database migrated before the table existed. The deployment would not
    // start on it; an operator's command says the same thing, and which
    // command creates the table, rather than a missing relation.
    let db = fresh_db(
        "conf_mcp_stored_queries_cli_unmigrated",
        Some(migrations_before_stored_queries()),
    );
    let dir = metadata_dir(&[]);
    let expected = "source `default` has no donat.stored_query, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations";
    let out = dir.join("dumped");
    for arguments in [
        vec!["memory", "list", "--source", "default"],
        vec![
            "memory",
            "forget",
            "--source",
            "default",
            "--subject",
            "alice",
            "--confirm",
            "alice",
        ],
        vec![
            "memory",
            "forget",
            "--source",
            "default",
            "--id",
            "00000000-0000-8000-8000-000000000001",
        ],
        vec![
            "memory",
            "dump",
            "--source",
            "default",
            "--out",
            out.to_str().expect("a UTF-8 path"),
        ],
    ] {
        let output = Command::new(engine_binary())
            .args(&arguments)
            .arg("--metadata-dir")
            .arg(&dir)
            .env("DONAT_DATABASE_URL", &db)
            .output()
            .expect("run donat");
        let mut said = String::from_utf8_lossy(&output.stdout).into_owned();
        said.push_str(&String::from_utf8_lossy(&output.stderr));
        assert!(!output.status.success(), "{arguments:?} succeeded:\n{said}");
        assert!(said.contains(expected), "{arguments:?}:\n{said}");
    }
    assert!(!out.exists(), "a dump that read nothing wrote nothing");

    // A source that is not this deployment's, and an id that is not one.
    let output = Command::new(engine_binary())
        .args(["memory", "list", "--source", "elsewhere", "--metadata-dir"])
        .arg(&dir)
        .env("DONAT_DATABASE_URL", &db)
        .output()
        .expect("run donat");
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("source `elsewhere` was not found in metadata"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new(engine_binary())
        .args([
            "memory",
            "forget",
            "--source",
            "default",
            "--id",
            "not-an-id",
            "--metadata-dir",
        ])
        .arg(&dir)
        .env("DONAT_DATABASE_URL", &db)
        .output()
        .expect("run donat");
    assert!(!output.status.success());
}

// ------------------------------------------- what an independent review found

/// Call `store_query` at `url` as `user` and the person `subject`, and return
/// the JSON-RPC `result`. A free function, so that a thread can make the call
/// while the test holds a row.
fn store_at(url: &str, subject: &str, arguments: Json) -> Json {
    let response: Json = reqwest::blocking::Client::new()
        .post(url)
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2025-06-18")
        .header("X-Donat-Role", "user")
        .header("X-Donat-User-Id", subject)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "store_query", "arguments": arguments }
        }))
        .send()
        .expect("the request is answered")
        .json()
        .expect("the answer is JSON");
    response["result"].clone()
}

/// Make every call in `calls` at the same moment, as `user` and `subject`,
/// and return each call's result.
fn at_once(s: &Running, subject: &str, calls: Vec<Json>) -> Vec<Json> {
    let url = format!("{}/mcp", s.base_url());
    let start = std::sync::Arc::new(std::sync::Barrier::new(calls.len()));
    let callers: Vec<_> = calls
        .into_iter()
        .map(|arguments| {
            let (url, subject, start) = (url.clone(), subject.to_string(), start.clone());
            std::thread::spawn(move || {
                start.wait();
                store_at(&url, &subject, arguments)
            })
        })
        .collect();
    callers
        .into_iter()
        .map(|caller| caller.join().expect("a caller finishes"))
        .collect()
}

/// Give `subject`, as `user`, `count` live pairs written straight into the
/// table: `Seeded question 1` was stored longest ago, `Seeded question
/// <count>` a minute ago. Filling a memory to its ceiling through the tool is
/// two hundred calls; what these cases are about is the call after that.
fn seed_live(s: &Running, subject: &str, count: i32) {
    database(s)
        .execute(
            "INSERT INTO donat.stored_query \
               (id, role, subject, tenant, question, tool, arguments, created_at, stored_at, expires_at) \
             SELECT gen_random_uuid(), 'user', $1, '', 'Seeded question ' || n, 'pets_lookup', '{}', \
                    at.stored, at.stored, now() + interval '89 days' \
             FROM generate_series(1, $2::int) AS n, \
                  LATERAL (SELECT now() - make_interval(mins => $2::int - n + 1) AS stored) AS at",
            &[&subject, &count],
        )
        .expect("seed a caller's live pairs");
}

/// The questions of `subject`'s live pairs, the one stored longest ago first.
fn live_questions(s: &Running, subject: &str) -> Vec<String> {
    database(s)
        .query(
            "SELECT question FROM donat.stored_query \
             WHERE subject = $1 AND superseded_at IS NULL AND expires_at > now() \
             ORDER BY stored_at, id",
            &[&subject],
        )
        .expect("read a caller's live pairs")
        .into_iter()
        .map(|row| row.get(0))
        .collect()
}

/// Whether a statement on the suite's database is waiting for a row another
/// transaction holds.
fn a_statement_waits_for_a_lock(db: &mut postgres::Client) -> bool {
    db.query_one(
        "SELECT EXISTS (SELECT 1 FROM pg_stat_activity \
                        WHERE datname = current_database() AND wait_event_type = 'Lock')",
        &[],
    )
    .expect("read the activity of the suite's database")
    .get(0)
}

/// A connection that is told of every statement that removed rows from
/// `donat.stored_query`, so that a test waits for a removal on the event and
/// never on the clock.
struct Removals {
    db: postgres::Client,
}

impl Removals {
    fn watch(s: &Running) -> Self {
        let mut db = database(s);
        db.batch_execute(
            "CREATE OR REPLACE FUNCTION public.stored_query_swept() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN
               PERFORM pg_notify('stored_query_swept', '');
               RETURN NULL;
             END $$;
             DROP TRIGGER IF EXISTS stored_query_swept ON donat.stored_query;
             CREATE TRIGGER stored_query_swept AFTER DELETE ON donat.stored_query
               FOR EACH STATEMENT EXECUTE FUNCTION public.stored_query_swept();
             LISTEN stored_query_swept;",
        )
        .expect("listen for removals");
        Self { db }
    }

    /// Wait until the table holds exactly the seeded rows `expected`, woken
    /// by each statement that removed a row. The deadline only bounds a
    /// removal that never comes.
    #[track_caller]
    fn until_only(&mut self, s: &Running, expected: &[u32], what: &str) {
        use postgres::fallible_iterator::FallibleIterator;
        let expected: Vec<String> = expected.iter().map(|number| seeded(*number)).collect();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        loop {
            let held = ids(s);
            if held == expected {
                return;
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!left.is_zero(), "{what}: the table still holds {held:?}");
            self.db
                .notifications()
                .timeout_iter(left)
                .next()
                .expect("wait for a removal");
        }
    }
}

/// One seeded row: `number` is the end of its id, `expires` and `superseded`
/// are SQL for when it expires and when it was superseded. It was stored 90
/// days before it expires, as the default `retention_days` would have it —
/// a row stored longer ago would be expired early by the sweep.
fn seed_row(
    s: &Running,
    number: u32,
    subject: &str,
    question: &str,
    expires: &str,
    superseded: &str,
) {
    database(s)
        .batch_execute(&format!(
            "INSERT INTO donat.stored_query \
               (id, role, subject, tenant, question, tool, arguments, \
                created_at, stored_at, expires_at, superseded_at) \
             VALUES ('{id}', 'user', '{subject}', '', '{question}', 'pets_lookup', '{{\"limit\": {number}}}', \
                     ({expires}) - interval '95 days', ({expires}) - interval '90 days', {expires}, {superseded})",
            id = seeded(number),
        ))
        .expect("seed a row");
}

/// Start the engine and return once the pass its sweep makes as it starts is
/// over, so that a case about what a *store* removes is not answered by the
/// sweep instead.
fn started_and_swept(s: &Running) {
    seed_row(
        s,
        900,
        "nobody",
        "Expired before the engine started?",
        "now() - interval '1 day'",
        "NULL",
    );
    let before: Vec<String> = ids(s);
    let mut removals = Removals::watch(s);
    // The first request starts the engine.
    listed_tools(s, "user");
    use postgres::fallible_iterator::FallibleIterator;
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while ids(s).contains(&seeded(900)) {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(
            !left.is_zero(),
            "the engine did not sweep as it started: the table still holds {before:?}"
        );
        removals
            .db
            .notifications()
            .timeout_iter(left)
            .next()
            .expect("wait for the start-up pass");
    }
}

// F1: the ceiling under the caller's own concurrency.

#[test]
fn a_burst_of_new_questions_at_the_ceiling_is_undone_by_the_next_store() {
    let s = served("mcp_stored_queries_burst");
    seed_live(&s, "alice", 200);
    assert_eq!(live_questions(&s, "alice").len(), 200);

    // Two bursts of new questions, each statement seeing the memory as it was
    // when it began: a burst may leave the caller over the ceiling.
    for burst in 0..2 {
        let calls = (0..8)
            .map(|n| sold(&format!("Burst {burst}, question {n}?")))
            .collect();
        for result in at_once(&s, "alice", calls) {
            assert_eq!(result["isError"], json!(false), "{result}");
        }
    }
    let after_the_bursts = live_questions(&s, "alice").len();
    assert!(after_the_bursts >= 200, "{after_the_bursts}");

    // One more store, alone, and the ceiling is a ceiling again: whatever
    // the bursts left over is gone, oldest first.
    stored_path(&s, "user", "alice", sold("One more, asked alone?"));
    let held = live_questions(&s, "alice");
    assert_eq!(
        held.len(),
        200,
        "after the bursts the caller held {after_the_bursts}; one store later it must be back at the ceiling"
    );
    assert_eq!(
        held.last().map(String::as_str),
        Some("One more, asked alone?")
    );
    // Every question of both bursts is younger than every seeded one, so all
    // sixteen are still there.
    for burst in 0..2 {
        for n in 0..8 {
            assert!(
                held.contains(&format!("Burst {burst}, question {n}?")),
                "{held:?}"
            );
        }
    }
    // Bob's memory is not Alice's ceiling.
    assert_eq!(live_questions(&s, "bob").len(), 0);
}

// F6: a pair that was just renewed is not the one evicted.

#[test]
fn a_pair_being_renewed_is_not_evicted_by_a_new_question() {
    let s = served("mcp_stored_queries_renewed");
    seed_live(&s, "alice", 200);
    let url = format!("{}/mcp", s.base_url());
    let oldest = "Seeded question 1";
    assert_eq!(live_questions(&s, "alice")[0], oldest);

    // A store of the oldest question renews its pair. Held open here: what
    // that store does to the row, in a transaction that has not finished.
    let mut renewing = database(&s);
    renewing
        .batch_execute(&format!(
            "BEGIN; \
             UPDATE donat.stored_query \
                SET stored_at = now(), expires_at = now() + interval '90 days' \
              WHERE subject = 'alice' AND question = '{oldest}'"
        ))
        .expect("renew the oldest pair and hold it");

    // A new question arrives at the ceiling, and the pair stored longest ago
    // — as this store sees the table — is the one being renewed.
    let storing =
        std::thread::spawn(move || store_at(&url, "alice", sold("Which pets came in today?")));
    // It either finishes, having left the held pair alone, or waits for it.
    let mut activity = database(&s);
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !storing.is_finished() && !a_statement_waits_for_a_lock(&mut activity) {
        assert!(
            std::time::Instant::now() < deadline,
            "the store neither finished nor waited"
        );
    }
    renewing
        .batch_execute("COMMIT")
        .expect("finish the renewal");
    let result = storing.join().expect("the store finishes");
    assert_eq!(result["isError"], json!(false), "{result}");

    // The renewal was acknowledged; its pair is there.
    let held = live_questions(&s, "alice");
    assert!(
        held.contains(&oldest.to_string()),
        "the pair that had just been renewed was evicted"
    );
    assert!(held.contains(&"Which pets came in today?".to_string()));

    // Nothing was evicted in its place, so the caller is one over — until
    // the next store, which leaves the renewed pair where it is.
    stored_path(&s, "user", "alice", sold("And which went out?"));
    let held = live_questions(&s, "alice");
    assert_eq!(held.len(), 200, "{held:?}");
    assert!(held.contains(&oldest.to_string()));
}

#[test]
fn a_pair_renewed_after_a_store_began_is_not_evicted() {
    let s = served("mcp_stored_queries_renewed_late");
    seed_live(&s, "alice", 200);
    let url = format!("{}/mcp", s.base_url());
    let mine = "Which pets have we sold?";
    // The caller's own question, stored through the tool; then one pair more
    // than the ceiling, written past it, so that the next store has a pair
    // to evict: the oldest, `Seeded question 2`.
    stored_path(&s, "user", "alice", sold(mine));
    database(&s)
        .execute(
            "INSERT INTO donat.stored_query \
               (id, role, subject, tenant, question, tool, arguments, stored_at, expires_at) \
             VALUES (gen_random_uuid(), 'user', 'alice', '', 'One too many?', 'pets_lookup', '{}', \
                     now() - interval '30 seconds', now() + interval '89 days')",
            &[],
        )
        .expect("write one pair past the ceiling");
    let oldest = "Seeded question 2";
    let held = live_questions(&s, "alice");
    assert_eq!((held.len(), held[0].as_str()), (201, oldest));

    // The store of `mine` begins — its view of the table is fixed — and then
    // waits for its own pair, which is held here.
    let mut holding = database(&s);
    holding
        .batch_execute(&format!(
            "BEGIN; SELECT 1 FROM donat.stored_query \
             WHERE subject = 'alice' AND question = '{mine}' FOR UPDATE"
        ))
        .expect("hold the caller's own pair");
    let storing = std::thread::spawn(move || store_at(&url, "alice", sold(mine)));
    let mut activity = database(&s);
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !a_statement_waits_for_a_lock(&mut activity) {
        assert!(
            std::time::Instant::now() < deadline && !storing.is_finished(),
            "the store did not wait for its own pair"
        );
    }
    // While it waits, the pair it would evict is renewed, and that is over
    // before the store goes on.
    database(&s)
        .execute(
            "UPDATE donat.stored_query \
                SET stored_at = now(), expires_at = now() + interval '90 days' \
              WHERE subject = 'alice' AND question = $1",
            &[&oldest],
        )
        .expect("renew the oldest pair");
    holding
        .batch_execute("COMMIT")
        .expect("let the store go on");
    let result = storing.join().expect("the store finishes");
    assert_eq!(result["isError"], json!(false), "{result}");

    assert!(
        live_questions(&s, "alice").contains(&oldest.to_string()),
        "a pair renewed after the store began was evicted as the oldest"
    );
}

// F9: what an eviction leaves behind, and what nothing sweeps.

#[test]
fn an_evicted_pair_takes_the_call_it_replaced_with_it() {
    let s = served("mcp_stored_queries_evicted_copy");
    seed_live(&s, "alice", 200);
    // The oldest pair replaced an earlier call once, and the newest did too.
    for (number, question) in [(1, "Seeded question 1"), (2, "Seeded question 200")] {
        seed_row(
            &s,
            number,
            "alice",
            question,
            "now() + interval '80 days'",
            "now() - interval '1 day'",
        );
    }
    // Only a store is at work below: the sweep has made its pass, and the
    // next is an hour away.
    started_and_swept(&s);
    assert_eq!(rows(&s), 202);

    // The 201st question evicts the oldest pair — and the call that pair had
    // replaced, which nothing could serve again.
    stored_path(&s, "user", "alice", sold("Which pets came in today?"));
    assert_eq!(live_questions(&s, "alice").len(), 200);
    assert_eq!(
        ids(&s)
            .into_iter()
            .filter(|id| *id == seeded(1) || *id == seeded(2))
            .collect::<Vec<_>>(),
        [seeded(2)],
        "the evicted pair's superseded call stayed behind; the kept pair's must not go"
    );
    assert_eq!(rows(&s), 201);
}

#[test]
fn memory_forget_expired_removes_what_no_sweep_will() {
    // The deployment let a role store once, and no longer does: its engine
    // runs no sweep, and what was stored would stay for good.
    let without = SERVED_MCP.replace("  store_query:\n    permissions: [user]\n", "");
    assert_ne!(without, SERVED_MCP);
    let s = served_with("mcp_stored_queries_cli_expired", &without);
    //   1  live                                         stays
    //   2  the call 1 replaced, superseded              stays
    //   3  an earlier superseded call of 1's question   goes: one version back
    //   4  live, expired                                goes
    //   5  superseded, expired                          goes
    //   6  superseded, its live pair gone               goes
    //   7  another person's live pair                   stays
    let soon = "now() + interval '80 days'";
    seed_row(&s, 1, "alice", "Kept?", soon, "NULL");
    seed_row(&s, 2, "alice", "Kept?", soon, "now() - interval '1 day'");
    seed_row(&s, 3, "alice", "Kept?", soon, "now() - interval '5 days'");
    seed_row(
        &s,
        4,
        "alice",
        "Expired?",
        "now() - interval '1 minute'",
        "NULL",
    );
    seed_row(
        &s,
        5,
        "alice",
        "Expired?",
        "now() - interval '1 day'",
        "now() - interval '90 days'",
    );
    seed_row(
        &s,
        6,
        "alice",
        "Evicted?",
        soon,
        "now() - interval '2 days'",
    );
    seed_row(&s, 7, "bob", "Kept?", soon, "NULL");
    assert!(!listed_tools(&s, "user").contains(&"store_query".to_string()));

    let forgot = donat_ok(
        &s,
        &["memory", "forget", "--source", "default", "--expired"],
    );
    assert!(forgot.contains("Forgot 4 pair(s)."), "{forgot}");
    assert_eq!(ids(&s), [seeded(1), seeded(2), seeded(7)]);
    let forgot = donat_ok(
        &s,
        &["memory", "forget", "--source", "default", "--expired"],
    );
    assert!(forgot.contains("Forgot 0 pair(s)."), "{forgot}");

    // It is one of three ways to say what to forget, and only one is said.
    let both = donat_refused(
        &s,
        &[
            "memory",
            "forget",
            "--source",
            "default",
            "--expired",
            "--id",
            &seeded(1),
        ],
    );
    assert!(
        both.contains("--id forgets pairs, --subject forgets a person and --expired forgets what expired: pass one of them"),
        "{both}"
    );
    assert_eq!(rows(&s), 3);
}

// F4: only a call that reads can be stored.

/// The served deployment with tools that write, all published to `user`: an
/// insert, an update and a delete on `pet`, and a saved mutation.
fn with_tools_that_write(suite: &str) -> Running {
    let mcp = SERVED_MCP
        .replace(
            "table_tools:\n",
            "  - name: pets_rename\n    description: Rename one pet.\n    source: { saved_query: { collection: agent, query: RenamePet } }\n    permissions: [user]\n    arguments: { id: The pet's id., name: Its new name. }\ntable_tools:\n",
        )
        .replace(
            "context:\n",
            "      - { operation: insert, name: pets_add, description: Add a pet., permissions: [user] }\n      - { operation: update, name: pets_update, description: Change pets., permissions: [user] }\n      - { operation: delete, name: pets_remove, description: Remove pets., permissions: [user] }\ncontext:\n",
        );
    let s = served_with(suite, &mcp);
    for operation in [
        json!({ "type": "create_insert_permission", "args": {
            "table": "pet", "role": "user",
            "permission": { "check": {}, "columns": "*" } } }),
        json!({ "type": "create_update_permission", "args": {
            "table": "pet", "role": "user",
            "permission": { "filter": {}, "check": {}, "columns": "*" } } }),
        json!({ "type": "create_delete_permission", "args": {
            "table": "pet", "role": "user",
            "permission": { "filter": {} } } }),
        json!({ "type": "add_query_to_collection", "args": {
            "collection_name": "agent",
            "query_name": "RenamePet",
            "query": "mutation ($id: Int!, $name: String!) { update_pet_by_pk(pk_columns: {id: $id}, _set: {name: $name}) { id } }" } }),
    ] {
        s.post("/v1/query", &operation, &[]);
    }
    s
}

#[test]
fn only_a_call_that_reads_can_be_stored() {
    let s = with_tools_that_write("mcp_stored_queries_read_only");
    let question = "Show my pets";
    // Each of these is published to `user`, and each call is one `user` could
    // make now. None of them answers a question: a pair that paired "show my
    // pets" with one of them would be handed back as the way to show pets.
    let writes = [
        (
            "pets_add",
            json!({ "objects": [{ "id": 9, "name": "Nine", "status": "available" }] }),
        ),
        (
            "pets_update",
            json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Renamed" } }),
        ),
        ("pets_remove", json!({ "where": { "id": { "_eq": 1 } } })),
        ("pets_rename", json!({ "id": 1, "name": "Renamed" })),
    ];
    let listed = listed_tools(&s, "user");
    for (tool, arguments) in &writes {
        assert!(
            listed.contains(&tool.to_string()),
            "{tool} is published: {listed:?}"
        );
        assert_eq!(
            refusal(
                &s,
                "user",
                Some("alice"),
                json!({ "nl_query": question, "tool": tool, "arguments": arguments }),
            ),
            // The words a tool that is not published is refused in.
            format!("tool `{tool}` is not published to role `user`"),
            "{tool}"
        );
    }
    assert_eq!(rows(&s), 0);
    // Nothing was run either: a refusal proves a call, it does not make it.
    let pets: i64 = database(&s)
        .query_one(
            "SELECT count(*) FROM pet WHERE name IN ('Rex', 'Milo', 'Luna')",
            &[],
        )
        .expect("count the pets")
        .get(0);
    assert_eq!(pets, 3);

    // The tools that read are stored as before: a table tool's query and a
    // saved query.
    stored_path(&s, "user", "alice", sold(question));
    stored_path(
        &s,
        "user",
        "alice",
        json!({ "nl_query": "Dogs?", "tool": "pets_by_category", "arguments": { "category": "dog" } }),
    );
    assert_eq!(rows(&s), 2);

    // A pair that names a tool that writes — however it came to be in the
    // table — is not served: the read proves what the store proves.
    for (number, (tool, arguments)) in writes.iter().enumerate() {
        database(&s)
            .execute(
                "INSERT INTO donat.stored_query \
                   (id, role, subject, tenant, question, tool, arguments, expires_at) \
                 VALUES (gen_random_uuid(), 'user', 'alice', '', $1, $2, $3::text::jsonb, now() + interval '89 days')",
                &[
                    &format!("Show my pets, {number}"),
                    tool,
                    &arguments.to_string(),
                ],
            )
            .expect("seed a pair that writes");
    }
    assert_eq!(rows(&s), 6);
    let mut served = stored_questions(&s, &as_person("user", Some("alice")));
    served.sort();
    assert_eq!(served, ["Dogs?", question]);
    let recalled = recalled(&s, &as_person("user", Some("alice")), "Show my pets, 0");
    assert!(
        recalled.contains(&(question.to_string(), "agent".to_string()))
            && recalled
                .iter()
                .all(|(question, _)| !question.starts_with("Show my pets, ")),
        "{recalled:?}"
    );
}

// The id of a pair is derived in the store statement; these are the values
// the derivation is pinned to.

#[test]
fn the_id_of_a_pair_frames_what_it_is_derived_from() {
    let s = served("mcp_stored_queries_id");
    let lookup =
        |question: &str| json!({ "nl_query": question, "tool": "pets_lookup", "arguments": {} });
    // SHA-256 over a label, the role, the subject, the tenant and the
    // question, each framed by its length, shaped as a version 8 UUID.
    // Adjacent values cannot slide into each other: `ab` asking `c` is not
    // `a` asking `bc`.
    assert_eq!(
        stored_path(&s, "user", "ab", lookup("c")),
        "stored_queries/7ce7d32a-c36c-8f41-bdd0-cd82c4cd011a"
    );
    assert_eq!(
        stored_path(&s, "user", "a", lookup("bc")),
        "stored_queries/947f6d84-d421-8dc4-872d-c277a7c472c2"
    );
    // The length that frames a value is its length in bytes, not letters.
    assert_eq!(
        stored_path(&s, "user", "zoe", lookup("Сколько pets — café?")),
        "stored_queries/e739426d-9266-81e4-88b0-d47056a229d2"
    );
    assert_eq!(rows(&s), 3);
}

// F5: the two refusals a deployment that stores nothing meets too.

#[test]
fn validate_refuses_the_agent_source_where_nobody_stores() {
    // The label is reserved whether or not this deployment lets anyone
    // store: a file that claimed it loaded before the tool existed.
    let file = "knowledge/examples/sold-pets.md";
    let dir = metadata_dir(&[
        (
            "mcp.yaml",
            &MCP.replace("  store_query:\n    permissions: [user]\n", ""),
        ),
        (
            file,
            &SOLD_PETS.replace("roles: [user]\n", "roles: [user]\nsource: agent\n"),
        ),
    ]);
    let (ok, output) = validate_against(&dir, validate_db());
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let expected = format!(
        "invalid knowledge file {}: source `agent` is reserved for queries an agent stored",
        dir.join(file).display()
    );
    assert!(output.contains(&expected), "{expected}\n---\n{output}");
}

// F7: the subject is a person.

#[test]
fn validate_refuses_a_subject_that_is_a_role() {
    assert_refused(
        &[(
            "mcp.yaml",
            &MCP.replace(
                "    permissions: [user]\n",
                "    permissions: [user]\n    subject: X-Donat-Role\n",
            ),
        )],
        "mcp.yaml: context.store_query.subject `X-Donat-Role` names a role, not a person: everyone acting in the role would share one memory",
    );
}

#[test]
fn a_custom_subject_variable_names_the_person() {
    // Only the `store_query` block: a `subject:` on a published tool is an
    // unknown key, and refused.
    let mcp = SERVED_MCP.replace(
        "  store_query:\n    permissions: [user]\n",
        "  store_query:\n    permissions: [user]\n    subject: X-Donat-Employee-Id\n",
    );
    assert_ne!(mcp, SERVED_MCP);
    let s = served_with("mcp_stored_queries_subject", &mcp);
    let question = "Which pets have we sold?";
    // The same login — one X-Donat-User-Id — on behalf of two employees.
    let employee = |id: &str| {
        let mut headers = as_person("user", Some("shared-login"));
        headers.push(("X-Donat-Employee-Id".to_string(), id.to_string()));
        headers
    };
    for id in ["e-1", "e-2"] {
        let result = store_with(&s, &employee(id), sold(question));
        assert_eq!(result["isError"], json!(false), "{result}");
    }
    let mut owners: Vec<String> = pairs(&s).into_iter().map(|pair| pair.subject).collect();
    owners.sort();
    assert_eq!(owners, ["e-1", "e-2"]);
    // Each is read their own, and the other's is not theirs.
    let another = "Which pets are pending?";
    let result = store_with(&s, &employee("e-1"), sold(another));
    assert_eq!(result["isError"], json!(false), "{result}");
    assert_eq!(stored_questions(&s, &employee("e-1")), [another, question]);
    assert_eq!(stored_questions(&s, &employee("e-2")), [question]);

    // The variable the deployment named is the one that counts: without it
    // the request is nobody's, whatever else it carries.
    assert_eq!(
        message_of(&store_with(
            &s,
            &as_person("user", Some("shared-login")),
            sold(question)
        )),
        "store_query needs to know who is storing: the request carries no x-donat-employee-id"
    );
    assert_eq!(
        stored_questions(&s, &as_person("user", Some("shared-login"))),
        Vec::<String>::new()
    );
    assert_eq!(rows(&s), 3);
}

/// A token for `role` whose claims are exactly `claims` beside the role.
fn token_with(role: &str, claims: Json) -> Vec<(String, String)> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is past 1970")
        .as_secs();
    let mut all = json!({ "iat": now, "exp": now + 3600, "roles": [role] });
    for (name, value) in claims.as_object().expect("claims are an object") {
        all[name] = value.clone();
    }
    let token = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &all,
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .expect("signing jwt");
    vec![("Authorization".to_string(), format!("Bearer {token}"))]
}

#[test]
fn a_null_subject_claim_is_nobody() {
    let s = tenanted("mcp_stored_queries_null_subject");
    let question = "Which products do we sell?";
    // A pair an engine that read the claim as text would have kept for the
    // person called `null`: everybody whose token carries no subject.
    database(&s)
        .execute(
            "INSERT INTO donat.stored_query \
               (id, role, subject, tenant, question, tool, arguments, expires_at) \
             VALUES (gen_random_uuid(), 'staff', 'null', $1, 'Whose is this?', 'products_lookup', '{}', \
                     now() + interval '89 days')",
            &[&ALPHA],
        )
        .expect("seed the pair of nobody in particular");

    // The claim is there and says nothing: `"sub": null`.
    let nobody = token_with("staff", json!({ "tenant": ALPHA, "sub": null }));
    assert_eq!(
        message_of(&store_with(&s, &nobody, products(question))),
        "store_query needs to know who is storing: the request carries no x-donat-user-id"
    );
    assert_eq!(rows(&s), 1);
    // Nor is such a caller read anything stored: only what the deployment
    // declared, which here is nothing.
    assert_eq!(stored_questions(&s, &nobody), Vec::<String>::new());
    assert_eq!(
        structured(
            &s,
            &nobody,
            "recall_queries",
            json!({ "question": "Whose is this?" })
        ),
        json!({ "matches": [] })
    );

    // A person is still a person.
    let somebody = token_for("staff", Some(ALPHA), "person-a");
    let result = store_with(&s, &somebody, products(question));
    assert_eq!(result["isError"], json!(false), "{result}");
    assert_eq!(stored_questions(&s, &somebody), [question]);
}

// F8: the table is the engine's.

#[test]
fn validate_refuses_tracking_the_table_stored_queries_are_kept_in() {
    for permission in [
        "      insert_permissions:\n        - role: user\n          permission: { columns: '*', check: {} }\n",
        "      select_permissions:\n        - role: user\n          permission: { columns: '*', filter: {} }\n",
    ] {
        let databases = format!(
            "{DATABASES}    - table: {{ schema: donat, name: stored_query }}\n{permission}"
        );
        let dir = metadata_dir(&[("databases/databases.yaml", &databases)]);
        let (ok, output) = validate_against(&dir, validate_db());
        assert!(!ok, "the deployment unexpectedly validated:\n{output}");
        let expected = format!(
            "invalid MCP metadata in {}: table `donat.stored_query` is tracked in source `default`; it holds what agents stored through store_query, and only the engine reads or writes it: remove it from the source's tables",
            dir.join("databases").display()
        );
        assert!(output.contains(&expected), "{expected}\n---\n{output}");
    }
}

// F11: what the tests named and did not prove.

/// How many statements on the suite's database are waiting for a row
/// another transaction holds.
fn statements_waiting_for_a_lock(db: &mut postgres::Client) -> i64 {
    db.query_one(
        "SELECT count(*) FROM pg_stat_activity \
         WHERE datname = current_database() AND wait_event_type = 'Lock'",
        &[],
    )
    .expect("read the activity of the suite's database")
    .get(0)
}

#[test]
fn concurrent_different_calls_for_one_question_each_keep_the_call_they_replaced() {
    let s = served("mcp_stored_queries_concurrent_calls");
    // Only stores are at work below: the sweep, which also removes a
    // superseded call that is not the latest of its question, has made its
    // pass and the next is an hour away.
    started_and_swept(&s);
    let url = format!("{}/mcp", s.base_url());
    let question = "Which pets have we sold?";
    let limited = |limit: u32| {
        json!({
            "nl_query": question,
            "tool": "pets_lookup",
            "arguments": { "where": { "status": { "_eq": "sold" } }, "limit": limit }
        })
    };
    let path = stored_path(&s, "user", "alice", limited(0));

    // Eight stores of the question, each with a call of its own, all begun
    // before any of them can finish: the pair is held here until every one
    // of them is waiting for it.
    let mut holding = database(&s);
    holding
        .batch_execute("BEGIN; SELECT 1 FROM donat.stored_query WHERE subject = 'alice' FOR UPDATE")
        .expect("hold the pair");
    let storing: Vec<_> = (1..=8)
        .map(|limit| {
            let (url, arguments) = (url.clone(), limited(limit));
            std::thread::spawn(move || store_at(&url, "alice", arguments))
        })
        .collect();
    let mut activity = database(&s);
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while statements_waiting_for_a_lock(&mut activity) < 8 {
        assert!(
            std::time::Instant::now() < deadline,
            "eight stores of one question did not all wait for its pair"
        );
    }
    holding.batch_execute("COMMIT").expect("release the pair");
    for store in storing {
        let result = store.join().expect("a store finishes");
        assert_eq!(result["isError"], json!(false), "{result}");
        assert_eq!(result["structuredContent"]["path"], json!(path));
    }

    // They took turns on the pair. Each replaced the call the one before it
    // left, and kept that call: one live pair, and every other call exactly
    // once — none lost, none copied twice. Stores that did not take turns
    // would each have copied the first call, which is all any of them could
    // see when it began.
    let kept = pairs(&s);
    assert_eq!(
        kept.iter().filter(|pair| !pair.superseded).count(),
        1,
        "{kept:?}"
    );
    assert_eq!(kept[0].path, path);
    let mut limits: Vec<u64> = kept
        .iter()
        .map(|pair| pair.arguments["limit"].as_u64().expect("a limit"))
        .collect();
    limits.sort();
    assert_eq!(limits, (0..=8).collect::<Vec<u64>>(), "{kept:?}");

    // The next store of the question keeps one version back and no more.
    assert_eq!(stored_path(&s, "user", "alice", limited(9)), path);
    let kept = pairs(&s);
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert_eq!(kept[0].arguments["limit"], json!(9));
}

#[test]
fn the_role_is_part_of_whose_a_pair_is() {
    // Both roles may store, and both are published the same tool.
    let mcp = SERVED_MCP.replace(
        "  store_query:\n    permissions: [user]\n",
        "  store_query:\n    permissions: [user, viewer]\n",
    );
    assert_ne!(mcp, SERVED_MCP);
    let s = served_with("mcp_stored_queries_two_roles", &mcp);
    let question = "Which pets are available?";
    let available = |limit: u32| json!({ "nl_query": question, "tool": "pets_available", "arguments": { "limit": limit } });
    // One person at two desks, asking the same question at each.
    let at_user = stored_path(&s, "user", "alice", available(2));
    let at_viewer = stored_path(&s, "viewer", "alice", available(3));
    assert_ne!(at_user, at_viewer, "a role is part of the pair's id");
    let mut owners: Vec<(String, String, Json)> = pairs(&s)
        .into_iter()
        .map(|pair| (pair.role, pair.subject, pair.arguments["limit"].clone()))
        .collect();
    owners.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        owners,
        [
            ("user".to_string(), "alice".to_string(), json!(2)),
            ("viewer".to_string(), "alice".to_string(), json!(3)),
        ]
    );
    // What was stored at one desk is not brought to the other, although the
    // call would prove there too.
    let limit_served = |role: &str| {
        let listed = structured(
            &s,
            &as_person(role, Some("alice")),
            "list_stored_queries",
            json!({ "source": "agent" }),
        );
        let queries = listed["queries"].as_array().expect("queries").clone();
        assert_eq!(queries.len(), 1, "{role}: {listed}");
        queries[0]["arguments"]["limit"].clone()
    };
    assert_eq!(limit_served("user"), json!(2));
    assert_eq!(limit_served("viewer"), json!(3));
    // Storing again at one desk replaces that desk's call and no other.
    assert_eq!(stored_path(&s, "viewer", "alice", available(4)), at_viewer);
    assert_eq!(limit_served("user"), json!(2));
    assert_eq!(limit_served("viewer"), json!(4));
}

#[test]
fn an_inherited_role_stores_and_recalls_as_itself() {
    let s = served("mcp_stored_queries_inherited");
    s.post(
        "/v1/query",
        &json!({ "type": "add_inherited_role", "args": { "role_name": "member", "role_set": ["user"] } }),
        &[],
    );
    // `member` is built on `user`, which the declaration names: it is listed
    // the tool, and what it stores is the role's it acted in.
    assert!(listed_tools(&s, "member").contains(&"store_query".to_string()));
    let question = "Which pets have we sold?";
    let path = stored_path(&s, "member", "alice", sold(question));
    let kept = pairs(&s);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(
        (kept[0].role.as_str(), kept[0].path.as_str()),
        ("member", path.as_str())
    );
    assert_eq!(
        stored_questions(&s, &as_person("member", Some("alice"))),
        [question]
    );
    // The same person acting as `user` is at another desk.
    assert_eq!(
        stored_questions(&s, &as_person("user", Some("alice"))),
        Vec::<String>::new()
    );
    assert_ne!(stored_path(&s, "user", "alice", sold(question)), path);
}

#[test]
fn the_sweep_runs_as_the_engine_starts() {
    // No interval is set, so the pass after the first is an hour away: what
    // is removed here is removed by the pass the engine makes as it starts.
    let s = served("mcp_stored_queries_sweep_start");
    seed_row(
        &s,
        1,
        "alice",
        "Kept?",
        "now() + interval '80 days'",
        "NULL",
    );
    seed_row(
        &s,
        4,
        "alice",
        "Expired?",
        "now() - interval '1 minute'",
        "NULL",
    );
    let mut removals = Removals::watch(&s);
    listed_tools(&s, "user");
    removals.until_only(&s, &[1], "the pass made as the engine starts");
}

#[test]
fn the_sweep_skips_a_pair_another_transaction_holds() {
    let s = Suite::new("mcp_stored_queries_sweep_held")
        .env("DONAT_STORED_QUERY_SWEEP_SECONDS", "1")
        .start();
    s.setup_v1q(&format!("{STORED}/setup.yaml"));
    s.set_mcp_metadata(serde_yaml::from_str::<McpMetadata>(SERVED_MCP).expect("mcp.yaml parses"));
    // Two expired pairs. A pass reaches the one that expired first, first.
    seed_row(
        &s,
        1,
        "alice",
        "Kept?",
        "now() + interval '80 days'",
        "NULL",
    );
    seed_row(
        &s,
        4,
        "alice",
        "Expired first?",
        "now() - interval '2 days'",
        "NULL",
    );
    seed_row(
        &s,
        5,
        "alice",
        "Expired later?",
        "now() - interval '1 day'",
        "NULL",
    );
    let mut removals = Removals::watch(&s);
    let mut holder = database(&s);
    holder
        .batch_execute(&format!(
            "BEGIN; SELECT 1 FROM donat.stored_query WHERE id = '{}' FOR UPDATE",
            seeded(4)
        ))
        .expect("hold the pair that expired first");

    // The engine starts and sweeps. The held pair is passed over and the
    // other goes: a pass that waited for the held pair would be waiting on
    // the first row it reached, with the second still in the table.
    listed_tools(&s, "user");
    removals.until_only(&s, &[1, 4], "a pass while a pair is held");

    // Released, the pair goes on a later pass.
    holder.batch_execute("ROLLBACK").expect("release the pair");
    removals.until_only(&s, &[1], "a pass after the pair is released");
}

// F2: a tenant is one tenant however its claim spells the key.

/// Two tenants whose registry key is a `uuid`.
const ALPHA_ID: &str = "0b9d8a6e-4f1c-4a5b-9c3d-2e1f0a9b8c7d";
const BETA_ID: &str = "7c1e2d3f-5a6b-4c8d-9e0f-1a2b3c4d5e6f";

/// That deployment with one pair stored in each tenant — in the first by a
/// token that spells the tenant in capitals, which the registry serves as the
/// same key — and the first tenant then suspended, as a tenant is before it
/// is removed.
fn two_uuid_tenants_with_pairs(name: &str) -> Running {
    let s = tenanted_keyed(name, ALPHA_ID, BETA_ID, Some("uuid"));
    let question = "Which products do we sell?";
    for (claim, person) in [
        (ALPHA_ID.to_uppercase(), "person-a"),
        (BETA_ID.to_string(), "person-b"),
    ] {
        let result = store_with(
            &s,
            &token_for("staff", Some(&claim), person),
            products(question),
        );
        assert_eq!(result["isError"], json!(false), "{result}");
    }
    assert_eq!(rows(&s), 2);
    database(&s)
        .execute(
            &format!(
                "UPDATE \"{}\".store SET status = 'suspended' WHERE id = $1::text::uuid",
                s.schema
            ),
            &[&ALPHA_ID],
        )
        .expect("suspend the tenant");
    s
}

#[test]
fn tenancy_erase_reaches_a_tenant_whose_claim_spelled_its_key_another_way() {
    let s = two_uuid_tenants_with_pairs("mcp_stored_queries_erase_spelling");
    // The operator names the tenant as the registry does.
    let erased = donat_ok(
        &s,
        &[
            "tenancy",
            "erase",
            "--tenant",
            ALPHA_ID,
            "--confirm",
            ALPHA_ID,
        ],
    );
    let left: Vec<(String, i64)> = rows_by_tenant(&s);
    assert_eq!(
        left,
        [(BETA_ID.to_string(), 1)],
        "the erased tenant's stored queries are still there:\n{erased}"
    );
    let line = erased
        .lines()
        .find(|line| line.contains("donat.stored_query"))
        .unwrap_or_else(|| panic!("the stored queries are reported:\n{erased}"));
    assert_eq!(line.split_whitespace().last(), Some("1"), "{erased}");
}

#[test]
fn tenancy_export_reaches_a_tenant_whose_claim_spelled_its_key_another_way() {
    let s = two_uuid_tenants_with_pairs("mcp_stored_queries_export_spelling");
    // Named as the registry spells it, and as the token did: one tenant.
    for (n, named) in [ALPHA_ID.to_string(), ALPHA_ID.to_uppercase()]
        .iter()
        .enumerate()
    {
        let out = std::env::temp_dir().join(format!(
            "donat_tenancy_export_spelling_{n}_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&out);
        donat_ok(
            &s,
            &[
                "tenancy",
                "export",
                "--tenant",
                named,
                "--out",
                out.to_str().expect("a UTF-8 path"),
            ],
        );
        let exported: Json = serde_json::from_str(
            &std::fs::read_to_string(out.join("donat.stored_query.json")).unwrap_or_else(|_| {
                panic!("the stored queries of `{named}` are exported beside the tables")
            }),
        )
        .expect("the export is JSON");
        let exported = exported.as_array().expect("a list of rows");
        assert_eq!(exported.len(), 1, "{exported:?}");
        assert_eq!(exported[0]["subject"], json!("person-a"));
        assert_eq!(exported[0]["tenant"], json!(ALPHA_ID));
    }
    assert_eq!(rows(&s), 2);
}

#[test]
fn a_tenant_claim_spelled_another_way_is_the_same_tenant() {
    let s = tenanted_keyed(
        "mcp_stored_queries_tenant_spelling",
        ALPHA_ID,
        BETA_ID,
        Some("uuid"),
    );
    let question = "Which products do we sell?";
    let spelled = |claim: &str| token_for("staff", Some(claim), "person-a");
    let path_of = |claim: &str| {
        let result = store_with(&s, &spelled(claim), products(question));
        assert_eq!(result["isError"], json!(false), "{claim}: {result}");
        result["structuredContent"]["path"]
            .as_str()
            .expect("a store returns its path")
            .to_string()
    };
    // Capitals, braces, no hyphens: the registry reads each as the key it
    // holds, and what is kept is the registry's own spelling of it.
    let canonical = path_of(ALPHA_ID);
    for claim in [
        ALPHA_ID.to_uppercase(),
        format!("{{{ALPHA_ID}}}"),
        ALPHA_ID.replace('-', ""),
    ] {
        assert_eq!(path_of(&claim), canonical, "{claim}");
        assert_eq!(
            stored_questions(&s, &spelled(&claim)),
            [question],
            "{claim}"
        );
    }
    let kept = pairs(&s);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].tenant, ALPHA_ID);
    // The other tenant is another tenant, however it is spelled.
    assert_eq!(
        stored_questions(
            &s,
            &token_for("staff", Some(&BETA_ID.to_uppercase()), "person-a")
        ),
        Vec::<String>::new()
    );
}

/// Lowering `retention_days` shortens what is already kept: a pair stored
/// under a longer period expires as if stored under this one, and the sweep
/// removes it. Storing a question again moves its expiry by the declared
/// days, and the replaced call keeps the expiry it had.
#[test]
fn a_shorter_retention_shortens_what_is_already_kept() {
    let s = Suite::new("mcp_stored_queries_shorter_retention")
        .env("DONAT_STORED_QUERY_SWEEP_SECONDS", "1")
        .start();
    s.setup_v1q(&format!("{STORED}/setup.yaml"));
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&SERVED_MCP.replace(
            "  store_query:\n    permissions: [user]\n",
            "  store_query:\n    permissions: [user]\n    retention_days: 30\n",
        ))
        .expect("mcp.yaml parses"),
    );
    // Written while the deployment kept 90 days.
    //   1  stored 40 days ago, expires in 50: past 30 days   goes
    //   2  stored 5 days ago, expires in 85                  stays, in 25
    database(&s)
        .batch_execute(
            "INSERT INTO donat.stored_query
               (id, role, subject, tenant, question, tool, arguments,
                created_at, stored_at, expires_at, superseded_at)
             VALUES
               ('00000000-0000-8000-8000-000000000001', 'user', 'alice', '', 'Old?', 'pets_lookup', '{}',
                now() - interval '40 days', now() - interval '40 days', now() + interval '50 days', NULL),
               ('00000000-0000-8000-8000-000000000002', 'user', 'alice', '', 'Recent?', 'pets_lookup', '{}',
                now() - interval '5 days', now() - interval '5 days', now() + interval '85 days', NULL);",
        )
        .expect("seed the table");
    let mut removals = Removals::watch(&s);
    // The first request starts the engine, which sweeps as it starts.
    stored_questions(&s, &as_person("user", Some("alice")));
    removals.until_only(&s, &[2], "the first pass");
    let days_left = |question: &str| -> Vec<i32> {
        database(&s)
            .query(
                "SELECT round(extract(epoch FROM expires_at - now()) / 86400)::int \
                 FROM donat.stored_query WHERE question = $1 \
                 ORDER BY superseded_at NULLS FIRST",
                &[&question],
            )
            .expect("read the expiry")
            .into_iter()
            .map(|row| row.get(0))
            .collect()
    };
    assert_eq!(days_left("Recent?"), [25]);

    // Stored again: the live call expires 30 days from now; the call it
    // replaced keeps its own expiry. Stored first through the tool, so the
    // second store finds it, then aged ten days.
    let store = |arguments: Json| {
        let stored = store_with(
            &s,
            &as_person("user", Some("alice")),
            json!({ "nl_query": "Again?", "tool": "pets_lookup", "arguments": arguments }),
        );
        assert_eq!(stored["isError"], json!(false), "{stored}");
    };
    store(json!({ "where": { "status": { "_eq": "sold" } } }));
    database(&s)
        .batch_execute(
            "UPDATE donat.stored_query \
             SET stored_at = stored_at - interval '10 days', \
                 expires_at = expires_at - interval '10 days' \
             WHERE question = 'Again?'",
        )
        .expect("age the pair");
    assert_eq!(days_left("Again?"), [20]);
    store(json!({ "where": { "status": { "_eq": "available" } } }));
    assert_eq!(days_left("Again?"), [30, 20]);
}
