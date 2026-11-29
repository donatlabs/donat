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

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use donat_conformance::{engine_binary, fixture_root, pg_admin_url};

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
