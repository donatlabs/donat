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
    FixtureColumn, FixtureColumnType, Running, Suite, TableFixture, Transport, engine_binary,
    fixture_root, pg_admin_url,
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
            vec![json!(ALPHA), json!("active")],
            vec![json!(BETA), json!("active")],
        ],
        role: "staff",
        allow_aggregations: false,
        mutations: false,
    });
    s.install_table(&TableFixture {
        name: "product",
        columns: PRODUCT,
        rows: vec![
            vec![json!(1), json!(ALPHA), json!("alpha-one")],
            vec![json!(2), json!(BETA), json!("beta-one")],
        ],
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
    let mut db = database(&s);
    db.batch_execute(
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
            now() - interval '1 day', now() - interval '1 day', now() + interval '89 days', NULL);

         -- The event the test waits on: a pass that removed something says so.
         CREATE FUNCTION public.stored_query_swept() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
           PERFORM pg_notify('stored_query_swept', '');
           RETURN NULL;
         END $$;
         CREATE TRIGGER stored_query_swept AFTER DELETE ON donat.stored_query
           FOR EACH STATEMENT EXECUTE FUNCTION public.stored_query_swept();
         LISTEN stored_query_swept;",
    )
    .expect("seed the table and listen for the sweep");

    // Wait until the table holds exactly `expected`, woken by each pass that
    // removed a row: on the event, never on the clock. The deadline only
    // bounds a sweep that never comes.
    let mut swept_to = |expected: &[u32], what: &str| {
        use postgres::fallible_iterator::FallibleIterator;
        let expected: Vec<String> = expected.iter().map(|number| seeded(*number)).collect();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        loop {
            let held = ids(&s);
            if held == expected {
                return;
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!left.is_zero(), "{what}: the table still holds {held:?}");
            db.notifications()
                .timeout_iter(left)
                .next()
                .expect("wait for the sweep");
        }
    };

    // The first request starts the engine, and the engine sweeps as it
    // starts. Reads never waited for it: the expired pair was not served.
    assert_eq!(
        stored_questions(&s, &as_person("user", Some("alice"))),
        ["Kept?"]
    );
    swept_to(&[1, 2, 7], "the first pass");

    // The sweep keeps running: a pair that expires later goes on a later
    // pass, and what is still in use stays.
    database(&s)
        .execute(
            "UPDATE donat.stored_query SET expires_at = now() - interval '1 second' WHERE id = $1::text::uuid",
            &[&seeded(7)],
        )
        .expect("expire bob's pair");
    swept_to(&[1, 2], "a later pass");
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
            "name what to forget: --id <uuid>, as often as needed, or --subject <id> --confirm <id>"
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
        both.contains("--id forgets pairs and --subject forgets a person: pass one of them"),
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

#[test]
fn memory_dump_writes_loadable_example_files() {
    let s = with_examples("mcp_stored_queries_cli_dump");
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
    // The same question with the same call, from another person: one example.
    stored_path(&s, "user", "bob", sold(weekly));
    stored_path(
        &s,
        "user",
        "bob",
        json!({ "nl_query": "???", "tool": "pets_available", "arguments": {} }),
    );

    // Into the deployment's own examples, where a reviewer will read them.
    let out = s.metadata_dir().join("knowledge/examples");
    let before: Vec<String> = file_names(&out);
    assert_eq!(before, ["available-pets.md", "dogs.md", "sold-pets.md"]);
    let out_arg = out.to_str().expect("a UTF-8 path");
    let dumped = donat_ok(
        &s,
        &["memory", "dump", "--source", "default", "--out", out_arg],
    );
    assert!(
        dumped.contains(&format!("Dumped 4 pair(s) to {out_arg}")),
        "{dumped}"
    );
    // A question is its file's name; one with no letter or digit is `query`;
    // and a name an analyst's file already has, for another question, is not
    // taken from it.
    assert_eq!(
        file_names(&out),
        [
            "available-pets.md",
            "dogs-2.md",
            "dogs.md",
            "query.md",
            "sold-pets.md",
            "which-pets-were-sold-this-week.md",
        ]
    );
    let weekly_file = out.join("which-pets-were-sold-this-week.md");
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
    assert_eq!(
        std::fs::read_to_string(out.join("dogs.md")).expect("read the analyst's file"),
        DOGS,
        "an analyst's file is not rewritten for another question"
    );
    // Nothing a file says is about the person or the tenant.
    for name in file_names(&out) {
        let text = std::fs::read_to_string(out.join(&name)).expect("read a file");
        assert!(
            !text.contains("alice") && !text.contains("bob"),
            "{name}:\n{text}"
        );
    }

    // What was dumped is an ordinary example: the deployment validates with
    // it, proven for the role it names like any an analyst wrote.
    let (ok, output) = validate_against(&s.metadata_dir(), s.db_url());
    assert!(ok, "the dumped examples must validate:\n{output}");

    // A reviewer adds a note; the question is stored again with another
    // call; the next dump rewrites the same file and keeps the note.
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
    let dumped = donat_ok(
        &s,
        &["memory", "dump", "--source", "default", "--out", out_arg],
    );
    // Two calls for one question now: Bob's and Alice's newer one. The one
    // stored last is written, and the dump says there were two.
    assert!(
        dumped.contains(
            "`Which pets were sold this week?` was stored with 2 different calls; the most recently stored is written"
        ),
        "{dumped}"
    );
    assert_eq!(file_names(&out).len(), 6, "no file was added");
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
    let (ok, output) = validate_against(&s.metadata_dir(), s.db_url());
    assert!(ok, "the dumped examples must validate:\n{output}");

    // One person's pairs, somewhere else.
    let bobs = std::env::temp_dir().join(format!("donat_memory_dump_bob_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&bobs);
    let dumped = donat_ok(
        &s,
        &[
            "memory",
            "dump",
            "--source",
            "default",
            "--subject",
            "bob",
            "--out",
            bobs.to_str().expect("a UTF-8 path"),
        ],
    );
    assert!(dumped.contains("Dumped 2 pair(s) to "), "{dumped}");
    assert_eq!(
        file_names(&bobs),
        ["query.md", "which-pets-were-sold-this-week.md"]
    );
    let nothing = donat_ok(
        &s,
        &[
            "memory",
            "dump",
            "--source",
            "default",
            "--subject",
            "carol",
            "--out",
            bobs.to_str().expect("a UTF-8 path"),
        ],
    );
    assert!(nothing.contains("No pairs to dump."), "{nothing}");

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
    // under the claim as the token spelled it, and read back.
    let served = token_for("staff", Some("1"), "person-a");
    let result = store_with(&s, &served, products(question));
    assert_eq!(result["isError"], json!(false), "{result}");
    assert_eq!(stored_questions(&s, &served), [question]);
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
