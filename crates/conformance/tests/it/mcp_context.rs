//! Deploy-time conformance for what a deployment declares for its agents to
//! know: `knowledge/` beside the metadata and `context:` in `mcp.yaml`.
//!
//! These are Donat-owned cases. Each one is a small metadata directory and the
//! sentence `donat validate` — or the engine at boot — refuses it with. A
//! knowledge file is either served to every role it names, with every name in
//! it one that role can reach through the tools published to it, or the
//! deployment does not start.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use donat_conformance::{engine_binary, fixture_root, pg_admin_url};

/// `user` reads everything, `viewer` reads a pet's id and name, and
/// `status_viewer` reads a pet's status. `order_item` is readable by `user`
/// and published by no tool.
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
CREATE TABLE order_item (
  id INT PRIMARY KEY,
  label TEXT NOT NULL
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
        - role: status_viewer
          permission: { columns: [status], filter: {} }
    - table: { schema: public, name: order_item }
      select_permissions:
        - role: user
          permission: { columns: '*', filter: {} }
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
      - name: PetsByCategory
        query: |
          query ($category: String!) {
            pet(where: {category: {name: {_eq: $category}}}) { id category { name } }
          }
";

/// `pets_available` for both roles, `pets_by_category` and `pets_lookup` for
/// `user`, `pets_lookup_viewer` for `viewer`.
const MCP: &str = "\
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
table_tools:
  - table: { schema: public, name: pet }
    operations:
      - { operation: query, name: pets_lookup, description: Search pets with a filter., permissions: [user] }
      - { operation: query, name: pets_lookup_viewer, description: Search pets by name., permissions: [viewer] }
context:
  permissions: [user, viewer]
  instructions: Pets are identified by id.
";

const STATUS_MEANING: &str = "\
---
description: A pet can be bought only while its status is available.
roles: [user]
applies_to:
  tools: [pets_lookup]
  columns: [pet.status]
---
A pet's `status` is available, pending or sold.
";

const PET_IDS: &str = "\
---
description: Pets are identified by id, never by name.
roles: [user, viewer]
applies_to:
  tables: [pet]
---
Two pets may share a name. Ask for the id.
";

const CATEGORY_NAMES: &str = "\
---
description: A category is known by its name.
roles: [user]
applies_to:
  tables: [category]
  columns: [category.name]
---
Categories are reached through the pets in them.
";

const AVAILABLE_PETS: &str = "\
---
question: Which pets are available?
tool: pets_available
arguments:
  limit: 2
roles: [user, viewer]
---
";

const SOLD_PETS: &str = "\
---
question: Which pets have we sold?
tool: pets_lookup
arguments:
  columns: [id, name]
  where: { status: { _eq: sold } }
  order_by: { id: asc }
roles: [user]
---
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

/// The knowledge of the deployment every case starts from. It validates.
const KNOWLEDGE: &[(&str, &str)] = &[
    ("knowledge/rules/status-meaning.md", STATUS_MEANING),
    ("knowledge/rules/pet-ids.md", PET_IDS),
    ("knowledge/rules/category-names.md", CATEGORY_NAMES),
    ("knowledge/examples/available-pets.md", AVAILABLE_PETS),
    ("knowledge/examples/sold-pets.md", SOLD_PETS),
    ("knowledge/examples/dogs.md", DOGS),
];

fn with_db(admin_url: &str, db: &str) -> String {
    let (prefix, _) = admin_url.rsplit_once('/').expect("PG_URL has a db path");
    format!("{prefix}/{db}")
}

/// A fresh database holding the three tables.
fn fresh_db(name: &str) -> String {
    let admin = pg_admin_url();
    let mut client = postgres::Client::connect(&admin, postgres::NoTls)
        .expect("connect to PG_URL (is postgres up?)");
    client
        .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
        .expect("drop the context test database");
    client
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .expect("create the context test database");
    let url = with_db(&admin, name);
    postgres::Client::connect(&url, postgres::NoTls)
        .expect("connect to the context test database")
        .batch_execute(TABLES)
        .expect("create the tables");
    url
}

/// `validate` only reads, so every validate case shares one database.
fn validate_db() -> &'static str {
    static DB: OnceLock<String> = OnceLock::new();
    DB.get_or_init(|| fresh_db("conf_mcp_context_validate"))
}

/// The deployment every case starts from, with `files` written over it.
fn metadata_dir(files: &[(&str, &str)]) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "dist_mcp_context_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let base = [
        ("version.yaml", "version: 3\n"),
        ("databases/databases.yaml", DATABASES),
        ("query_collections.yaml", QUERY_COLLECTIONS),
        ("mcp.yaml", MCP),
    ];
    for (rel, content) in base.iter().chain(KNOWLEDGE).chain(files) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("create metadata directory");
        std::fs::write(path, content).expect("write metadata file");
    }
    dir
}

fn validate(metadata_dir: &Path) -> (bool, String) {
    let output = Command::new(engine_binary())
        .args(["validate", "--metadata-dir"])
        .arg(metadata_dir)
        .env("DONAT_DATABASE_URL", validate_db())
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
    let (ok, output) = validate(&dir);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    assert!(
        output.contains(expected),
        "validate must say:\n{expected}\nbut said:\n{output}"
    );
}

#[test]
fn validate_accepts_knowledge_every_named_role_can_reach() {
    let dir = metadata_dir(&[]);
    let (ok, output) = validate(&dir);
    assert!(ok, "the deployment must validate:\n{output}");
}

#[test]
fn validate_refuses_knowledge_naming_an_undeclared_role() {
    let file = "knowledge/rules/audit.md";
    let dir = metadata_dir(&[(
        file,
        "---\ndescription: Audits are yearly.\nroles: [user, auditor]\n---\nEvery January.\n",
    )]);
    let (ok, output) = validate(&dir);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let expected = format!(
        "invalid knowledge file {}: role `auditor` holds no permission anywhere in this deployment",
        dir.join(file).display()
    );
    assert!(output.contains(&expected), "{expected}\n---\n{output}");

    // `context.permissions` itself is held to the same rule.
    assert_refused(
        &[(
            "mcp.yaml",
            &MCP.replace(
                "permissions: [user, viewer]\n  instructions",
                "permissions: [user, viewer, auditor]\n  instructions",
            ),
        )],
        "mcp.yaml: context role `auditor` holds no permission anywhere in this deployment",
    );
}

#[test]
fn validate_refuses_knowledge_naming_a_role_outside_context() {
    // `status_viewer` holds a permission, and the context tools are not
    // published to it.
    let file = "knowledge/rules/status-only.md";
    let dir = metadata_dir(&[(
        file,
        "---\ndescription: Statuses are lower case.\nroles: [status_viewer]\n---\nAlways.\n",
    )]);
    let (ok, output) = validate(&dir);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let expected = format!(
        "invalid knowledge file {}: role `status_viewer` is not in mcp.yaml context.permissions, so this file would never be served to it",
        dir.join(file).display()
    );
    assert!(output.contains(&expected), "{expected}\n---\n{output}");
}

#[test]
fn validate_refuses_a_published_tool_with_a_reserved_name() {
    assert_refused(
        &[(
            "mcp.yaml",
            &MCP.replace("name: pets_lookup_viewer", "name: describe_schema"),
        )],
        "mcp.yaml: tool name `describe_schema` is reserved for the engine's context tools",
    );
}

#[test]
fn validate_refuses_an_example_whose_tool_is_not_published_to_a_named_role() {
    let file = "knowledge/examples/sold-pets.md";
    let dir = metadata_dir(&[(
        file,
        &SOLD_PETS.replace("roles: [user]", "roles: [user, viewer]"),
    )]);
    let (ok, output) = validate(&dir);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let expected = format!(
        "invalid knowledge file {}: tool `pets_lookup` is not published to role `viewer`",
        dir.join(file).display()
    );
    assert!(output.contains(&expected), "{expected}\n---\n{output}");
}

#[test]
fn validate_refuses_example_with_hidden_where_column() {
    // `viewer` may read a pet's id and name. Its own lookup tool is the one a
    // live call would go through, and that call is refused the same way.
    assert_refused(
        &[(
            "knowledge/examples/available-by-status.md",
            "---\nquestion: Which pets can I buy?\ntool: pets_lookup_viewer\narguments:\n  where: { status: { _eq: available } }\nroles: [viewer]\n---\n",
        )],
        "$.knowledge: example:available-by-status: tool `pets_lookup_viewer` refuses these arguments for role `viewer`: 'where' contains non-selectable column",
    );

    // The same arguments are fine for the role that may read the column.
    let dir = metadata_dir(&[(
        "knowledge/examples/available-by-status.md",
        "---\nquestion: Which pets can I buy?\ntool: pets_lookup\narguments:\n  where: { status: { _eq: available } }\nroles: [user]\n---\n",
    )]);
    let (ok, output) = validate(&dir);
    assert!(ok, "`user` may filter by status:\n{output}");
}

#[test]
fn validate_refuses_example_with_undeclared_saved_query_variable() {
    let example = |arguments: &str| {
        format!(
            "---\nquestion: Which pets are available?\ntool: pets_available\narguments: {arguments}\nroles: [user, viewer]\n---\n"
        )
    };
    let file = "knowledge/examples/available-pets.md";
    assert_refused(
        &[(file, &example("{ limit: 2, status: available }"))],
        "$.knowledge: example:available-pets: tool `pets_available` has no argument `status` (declared: limit)",
    );
    assert_refused(
        &[(file, &example("{ limit: two }"))],
        "$.knowledge: example:available-pets: argument `limit` of tool `pets_available` must be an integer",
    );
    // A variable the saved query cannot run without.
    assert_refused(
        &[(
            "knowledge/examples/dogs.md",
            &DOGS.replace("  category: dog\n", "  {}\n"),
        )],
        "$.knowledge: example:dogs: tool `pets_by_category` requires argument `category`",
    );
}

#[test]
fn validate_refuses_rule_applying_to_unpublished_table() {
    // `user` may select `order_item`, and no tool published to it touches it.
    assert_refused(
        &[(
            "knowledge/rules/order-items.md",
            "---\ndescription: An order item has a label.\nroles: [user]\napplies_to:\n  tables: [order_item]\n---\nLabels are free text.\n",
        )],
        "$.knowledge: rule:order-items: applies_to.tables names `order_item`, which role `user` cannot reach through any tool published to it",
    );
}

#[test]
fn validate_refuses_rule_applying_to_a_column_a_named_role_cannot_see() {
    let rule = |roles: &str, column: &str| {
        format!(
            "---\ndescription: A rule about one column.\nroles: {roles}\napplies_to:\n  columns: [{column}]\n---\nRead it carefully.\n"
        )
    };
    let file = "knowledge/rules/one-column.md";
    // `viewer` reaches `pet`, and not its status.
    assert_refused(
        &[(file, &rule("[user, viewer]", "pet.status"))],
        "$.knowledge: rule:one-column: applies_to.columns names `pet.status`, which role `viewer` cannot see through any tool published to it",
    );
    // `user` reaches `category` only through a saved query that reads `name`.
    assert_refused(
        &[(file, &rule("[user]", "category.id"))],
        "$.knowledge: rule:one-column: applies_to.columns names `category.id`, which role `user` cannot see through any tool published to it",
    );
    assert_refused(
        &[(file, &rule("[user]", "pet.colour"))],
        "$.knowledge: rule:one-column: applies_to.columns names `pet.colour`, which is not a column of `pet`",
    );
    assert_refused(
        &[(file, &rule("[user]", "status"))],
        "applies_to.columns entry `status` must be <table>.<column>",
    );
}

#[test]
fn validate_reports_every_unprovable_file_at_once() {
    let dir = metadata_dir(&[
        (
            "knowledge/rules/order-items.md",
            "---\ndescription: An order item has a label.\nroles: [user]\napplies_to:\n  tables: [order_item]\n---\nLabels are free text.\n",
        ),
        (
            "knowledge/examples/available-pets.md",
            "---\nquestion: Which pets are available?\ntool: pets_available\narguments: { status: available }\nroles: [user, viewer]\n---\n",
        ),
    ]);
    let (ok, output) = validate(&dir);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    for expected in [
        "rule:order-items: applies_to.tables names `order_item`",
        "example:available-pets: tool `pets_available` has no argument `status`",
    ] {
        assert!(output.contains(expected), "{expected}\n---\n{output}");
    }
}

#[test]
fn validate_refuses_rules_that_exceed_what_get_instructions_returns() {
    // Sixteen rules of the largest body a rule may have are already more than
    // one answer holds, once each carries its heading and description.
    let description = "A long rule.";
    let body = "x".repeat(16_384);
    let files: Vec<(String, String)> = (0..16)
        .map(|n| {
            (
                format!("knowledge/rules/long-{n:02}.md"),
                format!("---\ndescription: {description}\nroles: [viewer]\n---\n{body}\n"),
            )
        })
        .collect();
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(rel, content)| (rel.as_str(), content.as_str()))
        .collect();

    // What `viewer` is served: these sixteen and `pet-ids`, in id order, each
    // under its heading, joined by a blank line.
    let mut blocks: Vec<String> = (0..16)
        .map(|n| format!("## rules/long-{n:02}.md\n\n{description}\n\n{body}"))
        .collect();
    blocks.push(
        "## rules/pet-ids.md\n\nPets are identified by id, never by name.\n\nTwo pets may share a name. Ask for the id."
            .to_string(),
    );
    let bytes = blocks.join("\n\n").len();
    assert!(bytes > 262_144);

    assert_refused(
        &files,
        &format!(
            "$.knowledge: the rules role `viewer` may read are {bytes} bytes; get_instructions returns at most 262144"
        ),
    );
}

/// A port nothing is listening on at the moment it is returned.
fn unused_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind an ephemeral port")
        .local_addr()
        .expect("read the bound address")
        .port()
}

#[test]
fn engine_refuses_to_boot_with_an_unprovable_example() {
    let db = fresh_db("conf_mcp_context_boot");
    let migrations = fixture_root().join("../../../migrations");
    let migrate = Command::new(engine_binary())
        .arg("migrate")
        .arg("--migrations-dir")
        .arg(&migrations)
        .env("DONAT_DATABASE_URL", &db)
        .output()
        .expect("run donat migrate");
    assert!(
        migrate.status.success(),
        "donat migrate failed:\n{}{}",
        String::from_utf8_lossy(&migrate.stdout),
        String::from_utf8_lossy(&migrate.stderr)
    );

    let dir = metadata_dir(&[(
        "knowledge/examples/available-by-status.md",
        "---\nquestion: Which pets can I buy?\ntool: pets_lookup_viewer\narguments:\n  where: { status: { _eq: available } }\nroles: [viewer]\n---\n",
    )]);
    let log_path = dir.join("engine.log");
    let log = std::fs::File::create(&log_path).expect("create the engine log");
    let mut child = Command::new(engine_binary())
        .arg("--port")
        .arg(unused_port().to_string())
        .arg("--metadata-dir")
        .arg(&dir)
        .env("DONAT_DATABASE_URL", &db)
        .env("DONAT_GRAPHQL_DATABASE_URL", &db)
        // A boot that can resolve no session refuses before it reads the
        // knowledge; one explicit role for every request satisfies it.
        .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")
        .stdout(Stdio::from(log.try_clone().expect("share the engine log")))
        .stderr(Stdio::from(log))
        .spawn()
        .expect("start donat");

    // The engine retries its first source sync before it gives up. The exit
    // is the event waited on; the deadline only bounds an engine that came up
    // and is serving the example it could not prove.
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
                "the engine is still running with an example it cannot prove:\n{}",
                std::fs::read_to_string(&log_path).unwrap_or_default()
            );
        }
    };
    let output = std::fs::read_to_string(&log_path).expect("read the engine log");
    assert!(!status.success(), "the engine exited cleanly:\n{output}");
    let expected = "example:available-by-status: tool `pets_lookup_viewer` refuses these arguments for role `viewer`: 'where' contains non-selectable column";
    assert!(output.contains(expected), "{expected}\n---\n{output}");
}
