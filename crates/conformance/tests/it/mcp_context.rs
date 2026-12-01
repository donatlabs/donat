//! Conformance for what a deployment declares for its agents to know —
//! `knowledge/` beside the metadata and `context:` in `mcp.yaml` — and for the
//! five engine-owned tools that serve it.
//!
//! These are Donat-owned cases, in two halves. The first is deploy time: each
//! case is a small metadata directory and the sentence `donat validate` — or
//! the engine at boot — refuses it with. A knowledge file is either served to
//! every role it names, with every name in it one that role can reach through
//! the tools published to it, or the deployment does not start.
//!
//! The second is the tools themselves, called over `/mcp` as a role: the
//! fixtures under `fixtures/mcp/context/` hold the exact structured results,
//! and the tests here hold what a fixture cannot — the harness drops
//! `result.content` before it compares, so the text a client without
//! `structuredContent` gives its model, and every refusal's message, are
//! asserted in Rust.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use donat_conformance::{
    Running, Suite, Transport, VALIDATE_SESSION_ENV, engine_binary, fixture_root, pg_admin_url,
};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};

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
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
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
fn validate_refuses_each_reserved_name_without_a_context_section() {
    // The five names are the engine's in every `mcp.yaml`: a deployment that
    // adds `context:` later must not find a tool of its own shadowed. So the
    // deployment here has no `context:` section, and no knowledge.
    let (published, _) = MCP
        .split_once("context:")
        .expect("mcp.yaml has a context section");
    for name in CONTEXT_TOOLS {
        for mcp in [
            // As a table tool, and as a saved-query tool.
            published.replace("name: pets_lookup_viewer", &format!("name: {name}")),
            published.replace("name: pets_by_category", &format!("name: {name}")),
        ] {
            let dir = metadata_dir(&[("mcp.yaml", &mcp)]);
            std::fs::remove_dir_all(dir.join("knowledge")).expect("remove the knowledge");
            let (ok, output) = validate(&dir);
            assert!(!ok, "`{name}` unexpectedly validated:\n{output}");
            let expected =
                format!("mcp.yaml: tool name `{name}` is reserved for the engine's context tools");
            assert!(output.contains(&expected), "{expected}\n---\n{output}");
        }
    }
    // Without a reserved name the same deployment validates.
    let dir = metadata_dir(&[("mcp.yaml", published)]);
    std::fs::remove_dir_all(dir.join("knowledge")).expect("remove the knowledge");
    let (ok, output) = validate(&dir);
    assert!(ok, "the deployment must validate:\n{output}");
}

#[test]
fn validate_refuses_a_rule_with_tags() {
    // A rule is returned whole by `get_instructions`, so nothing would read
    // its tags: the key is refused like any the engine does not know.
    let file = "knowledge/rules/pet-ids.md";
    let dir = metadata_dir(&[(
        file,
        &PET_IDS.replace(
            "roles: [user, viewer]",
            "roles: [user, viewer]\ntags: [pets]",
        ),
    )]);
    let (ok, output) = validate(&dir);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let expected = format!(
        "invalid knowledge file {}: front matter is not valid: unknown field `tags`",
        dir.join(file).display()
    );
    assert!(output.contains(&expected), "{expected}\n---\n{output}");
}

#[test]
fn validate_refuses_a_knowledge_file_with_an_invisible_character() {
    // A zero-width space in a rule's body: text a model reads and a reviewer
    // of the file cannot see. The refusal names the file, the line and the
    // code point.
    let file = "knowledge/rules/pet-ids.md";
    let dir = metadata_dir(&[(
        file,
        &PET_IDS.replace("Ask for the id.", "Ask for the\u{200b} id."),
    )]);
    let (ok, output) = validate(&dir);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let expected = format!(
        "invalid knowledge file {}: line 7 contains an invisible character (U+200B)",
        dir.join(file).display()
    );
    assert!(output.contains(&expected), "{expected}\n---\n{output}");
}

#[test]
fn validate_accepts_a_saved_query_with_a_fragment_that_spreads_itself() {
    // The walk that finds which tables a saved query reaches ends on a
    // fragment that spreads itself, twice. (The GraphQL layer refuses the
    // document when it is called; `validate` must come back to say anything
    // at all.) The deadline is what fails this when the walk does not end.
    let cyclic = QUERY_COLLECTIONS.replace(
        "pet(order_by: {id: asc}, limit: $limit) { id name }\n          }",
        "pet(order_by: {id: asc}, limit: $limit) { ...f }\n          }\n          fragment f on pet { ...f ...f id name }",
    );
    assert_ne!(cyclic, QUERY_COLLECTIONS);
    let dir = metadata_dir(&[("query_collections.yaml", &cyclic)]);
    let child = Command::new(engine_binary())
        .args(["validate", "--metadata-dir"])
        .arg(&dir)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .env("DONAT_DATABASE_URL", validate_db())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run donat validate");
    let pid = child.id();
    let (sent, exited) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(child.wait_with_output());
    });
    let output = match exited.recv_timeout(Duration::from_secs(60)) {
        Ok(output) => output.expect("wait for donat validate"),
        Err(_) => {
            let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
            panic!("`donat validate` did not finish on a fragment that spreads itself");
        }
    };
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.status.success(),
        "the deployment must validate:\n{said}"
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

    let dir = metadata_dir(&[
        (
            "knowledge/examples/available-by-status.md",
            "---\nquestion: Which pets can I buy?\ntool: pets_lookup_viewer\narguments:\n  where: { status: { _eq: available } }\nroles: [viewer]\n---\n",
        ),
        (
            "knowledge/examples/sorted-by-status.md",
            "---\nquestion: Which pets come first?\ntool: pets_lookup_viewer\narguments:\n  order_by: { status: asc }\nroles: [viewer]\n---\n",
        ),
    ]);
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
    // Every file that is wrong, in one refusal: not one per restart.
    assert!(
        output.contains("example:sorted-by-status: tool `pets_lookup_viewer` refuses these arguments for role `viewer`"),
        "the second example is not named\n---\n{output}"
    );
    // The database answered; what is wrong is the metadata, so the engine
    // says so at once instead of waiting for a database that is not late.
    assert!(
        !output.contains("database not ready"),
        "a metadata error was retried as a database one\n---\n{output}"
    );
}

// ------------------------------------------------------------ the five tools

/// Where the context-tool fixtures live, under the fixture root.
const CONTEXT: &str = "mcp/context";

/// What the served deployment publishes: a saved query for both roles, a
/// second saved query and a table tool for `user` alone, and the context tools
/// for both. `status_viewer` holds a permission and is published nothing.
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
context:
  permissions: [user, viewer]
  instructions: Pets are identified by id.
";

const SERVED_AVAILABLE_PETS: &str = "\
---
question: Which pets are available?
tool: pets_available
arguments:
  limit: 2
roles: [user, viewer]
tags: [catalogue]
---
";

const SERVED_SOLD_PETS: &str = "\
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

/// The knowledge of the served deployment: two rules, of which `viewer` may
/// read one, and three worked examples, of which `viewer` may read one.
const SERVED_KNOWLEDGE: &[(&str, &str)] = &[
    ("rules/status-meaning.md", STATUS_MEANING),
    ("rules/pet-ids.md", PET_IDS),
    ("examples/available-pets.md", SERVED_AVAILABLE_PETS),
    ("examples/sold-pets.md", SERVED_SOLD_PETS),
    ("examples/dogs.md", DOGS),
];

/// The deployment the context-tool fixtures run against, not yet started.
fn served(suite: &str) -> Running {
    let s = Suite::new(suite).start();
    s.setup_v1q(&format!("{CONTEXT}/setup.yaml"));
    s.set_mcp_metadata(serde_yaml::from_str::<McpMetadata>(SERVED_MCP).expect("mcp.yaml parses"));
    for (rel, text) in SERVED_KNOWLEDGE {
        s.add_knowledge_file(rel, text);
    }
    s
}

fn as_role(role: &str) -> Vec<(String, String)> {
    vec![("X-Donat-Role".to_string(), role.to_string())]
}

/// Call one tool as `role` and return the JSON-RPC `result`.
#[track_caller]
fn call(s: &Running, role: &str, tool: &str, arguments: Json) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": tool, "arguments": arguments }
        }),
        &as_role(role),
    );
    assert_eq!(status, 200, "{response}");
    assert!(response.get("error").is_none(), "{response}");
    response["result"].clone()
}

/// The structured result of a call that must succeed.
#[track_caller]
fn structured(s: &Running, role: &str, tool: &str, arguments: Json) -> Json {
    let result = call(s, role, tool, arguments);
    assert_eq!(result["isError"], json!(false), "{tool}: {result}");
    result["structuredContent"].clone()
}

/// The message of a call that must be refused.
#[track_caller]
fn refusal(s: &Running, role: &str, tool: &str, arguments: Json) -> String {
    let result = call(s, role, tool, arguments);
    assert_eq!(result["isError"], json!(true), "{tool}: {result}");
    assert!(
        result.get("structuredContent").is_none(),
        "a refusal carries no structured result: {result}"
    );
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("a refusal carries its message as text: {result}"))
        .to_string()
}

/// The names `tools/list` gives `role`, in order.
#[track_caller]
fn listed_tools(s: &Running, role: &str) -> Vec<String> {
    let (status, response) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
        &as_role(role),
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

const CONTEXT_TOOLS: [&str; 5] = [
    "get_instructions",
    "recall_queries",
    "list_stored_queries",
    "describe_schema",
    "get_context",
];

#[test]
fn mcp_context_tools() {
    let s = served("mcp_context_tools");

    for fixture in [
        "initialize_instructions.yaml",
        "tools_list_with_context.yaml",
        "tools_list_without_context_role.yaml",
        "get_instructions_user.yaml",
        "get_instructions_viewer.yaml",
        "list_stored_queries_user.yaml",
        "list_stored_queries_by_source.yaml",
        "describe_schema_user.yaml",
        "describe_schema_viewer.yaml",
        "describe_schema_hides_unpublished_table.yaml",
        "context_tool_unknown_argument_rejected.yaml",
        "recall_queries_user.yaml",
        "recall_queries_substring_bonus.yaml",
        "recall_queries_viewer_empty.yaml",
        "recall_queries_empty_question_rejected.yaml",
        "recall_queries_limit_out_of_range_rejected.yaml",
        "get_context_full.yaml",
    ] {
        s.check_query_f(&format!("{CONTEXT}/{fixture}"), Transport::Http);
    }

    s.teardown_v1q(&format!("{CONTEXT}/teardown.yaml"));
}

#[test]
fn context_tools_are_listed_before_the_published_ones_for_an_admitted_role() {
    let s = served("mcp_context_listing");
    assert_eq!(
        listed_tools(&s, "user"),
        [
            "get_instructions",
            "recall_queries",
            "list_stored_queries",
            "describe_schema",
            "get_context",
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
        ]
    );
    assert_eq!(listed_tools(&s, "status_viewer"), Vec::<String>::new());
}

#[test]
fn context_tool_text_is_the_json_of_the_structured_result() {
    let s = served("mcp_context_text");
    let calls = [
        ("get_instructions", json!({})),
        ("recall_queries", json!({ "question": "which pets" })),
        ("list_stored_queries", json!({})),
        ("describe_schema", json!({})),
        ("get_context", json!({ "question": "which pets are sold" })),
    ];
    for role in ["user", "viewer"] {
        for (tool, arguments) in &calls {
            let result = call(&s, role, tool, arguments.clone());
            assert_eq!(
                result["isError"],
                json!(false),
                "{tool} as {role}: {result}"
            );
            let content = result["content"]
                .as_array()
                .unwrap_or_else(|| panic!("{tool} as {role} has content: {result}"));
            assert_eq!(content.len(), 1, "{tool} as {role}: {result}");
            assert_eq!(content[0]["type"], json!("text"), "{tool} as {role}");
            let text = content[0]["text"]
                .as_str()
                .unwrap_or_else(|| panic!("{tool} as {role} has text: {result}"));
            let parsed: Json = serde_json::from_str(text).unwrap_or_else(|error| {
                panic!("{tool} as {role}: text is not JSON ({error}): {text}")
            });
            assert!(parsed.is_object(), "{tool} as {role}: {text}");
            assert_eq!(
                parsed, result["structuredContent"],
                "{tool} as {role}: the text is the structured result"
            );
        }
    }

    // The text a model reads is the rule itself, not a pointer to it.
    let result = call(&s, "viewer", "get_instructions", json!({}));
    let text = result["content"][0]["text"].as_str().expect("text");
    assert!(text.contains("Two pets may share a name."), "{text}");
    assert!(!text.contains("status-meaning"), "{text}");
}

#[test]
fn context_tools_refuse_bad_arguments_by_name() {
    let s = served("mcp_context_arguments");
    let cases = [
        (
            "get_instructions",
            json!({ "role": "user" }),
            "unknown argument",
        ),
        ("describe_schema", json!({ "page": 2 }), "unknown argument"),
        (
            "recall_queries",
            json!({ "question": "pets", "source": "user" }),
            "unknown argument",
        ),
        (
            "recall_queries",
            json!({}),
            "question must be a non-empty string",
        ),
        (
            "recall_queries",
            json!({ "question": "" }),
            "question must be a non-empty string",
        ),
        (
            "recall_queries",
            json!({ "question": " \t " }),
            "question must be a non-empty string",
        ),
        (
            "recall_queries",
            json!({ "question": 7 }),
            "question must be a non-empty string",
        ),
        (
            "recall_queries",
            json!({ "question": "x".repeat(513) }),
            "question must be at most 512 bytes",
        ),
        (
            "recall_queries",
            json!({ "question": "pets", "limit": 0 }),
            "limit must be between 1 and 20",
        ),
        (
            "recall_queries",
            json!({ "question": "pets", "limit": 21 }),
            "limit must be between 1 and 20",
        ),
        (
            "recall_queries",
            json!({ "question": "pets", "limit": "3" }),
            "limit must be between 1 and 20",
        ),
        (
            "recall_queries",
            json!({ "question": "pets", "limit": 2.5 }),
            "limit must be between 1 and 20",
        ),
        (
            "list_stored_queries",
            json!({ "limit": 0 }),
            "limit must be between 1 and 1000",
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
            "get_context",
            json!({}),
            "question must be a non-empty string",
        ),
        (
            "get_context",
            json!({ "question": "pets", "limit": 21 }),
            "limit must be between 1 and 20",
        ),
        (
            "get_context",
            json!({ "question": "pets", "item_type": "table" }),
            "item_type must be one of model, column, relationship",
        ),
        (
            // A deployment without the metric tools has no cube to narrow to.
            "get_context",
            json!({ "question": "pets", "item_type": "cube" }),
            "item_type must be one of model, column, relationship",
        ),
        (
            "get_context",
            json!({ "question": "pets", "item_type": 1 }),
            "item_type must be one of model, column, relationship",
        ),
        (
            "get_context",
            json!({ "question": "pets", "model_name": 1 }),
            "model_name must be a string",
        ),
    ];
    for (tool, arguments, expected) in cases {
        assert_eq!(
            refusal(&s, "user", tool, arguments.clone()),
            expected,
            "{tool} {arguments}"
        );
    }

    // The largest question and the widest limits are served.
    let longest = "x".repeat(512);
    structured(
        &s,
        "user",
        "recall_queries",
        json!({ "question": longest, "limit": 20 }),
    );
    structured(
        &s,
        "user",
        "recall_queries",
        json!({ "question": "pets", "limit": 1 }),
    );
    structured(&s, "user", "list_stored_queries", json!({ "limit": 1000 }));
    // An optional argument given as null is one that was not given.
    let all = structured(
        &s,
        "user",
        "list_stored_queries",
        json!({ "source": null, "limit": null }),
    );
    assert_eq!(all["queries"].as_array().map(Vec::len), Some(3), "{all}");
}

#[test]
fn a_role_outside_context_permissions_cannot_call_a_context_tool() {
    let s = served("mcp_context_outsider");
    // `status_viewer` holds a permission; `stranger` is a role nothing in the
    // deployment declares. Neither is told whether the tool has anything to
    // say: both get what a published tool hidden from a role answers.
    for role in ["status_viewer", "stranger"] {
        for tool in CONTEXT_TOOLS {
            let arguments = match tool {
                "recall_queries" | "get_context" => json!({ "question": "which pets" }),
                _ => json!({}),
            };
            assert_eq!(
                refusal(&s, role, tool, arguments),
                "tool is not available for this role",
                "{tool} as {role}"
            );
        }
        assert!(
            !listed_tools(&s, role)
                .iter()
                .any(|name| CONTEXT_TOOLS.contains(&name.as_str())),
            "{role} is listed no context tool"
        );
    }
    // The same answer a business tool published to somebody else gives.
    assert_eq!(
        refusal(&s, "status_viewer", "pets_lookup", json!({})),
        "tool is not available for this role"
    );

    // The role is looked at before the arguments are: a call that would be
    // refused from anyone — an unknown argument, a question that is not a
    // string, a limit out of range — tells an outsider nothing about what the
    // tool takes.
    let invalid = json!({ "question": 7, "limit": 0, "no_such_argument": true });
    for tool in CONTEXT_TOOLS {
        assert_eq!(
            refusal(&s, "status_viewer", tool, invalid.clone()),
            "tool is not available for this role",
            "{tool} with invalid arguments"
        );
        assert_eq!(
            refusal(&s, "user", tool, invalid.clone()),
            "unknown argument",
            "{tool} with invalid arguments, as a role it is published to"
        );
    }
}

#[test]
fn an_inherited_role_is_served_only_the_examples_it_could_call() {
    // `manager` is `user` and more, with a select permission of its own on
    // `pet` that leaves `status` out: a direct permission replaces what the
    // parents grant.
    let s = served("mcp_context_inherited");
    s.edit_metadata(|metadata| {
        metadata.inherited_roles.push(
            serde_json::from_value(json!({ "role_name": "manager", "role_set": ["user"] }))
                .expect("an inherited role parses"),
        );
        let pet = metadata
            .sources
            .iter_mut()
            .flat_map(|source| source.tables.iter_mut())
            .find(|entry| entry.table.name() == "pet")
            .expect("pet is tracked");
        pet.select_permissions.push(
            serde_json::from_value(json!({
                "role": "manager",
                "permission": { "filter": {}, "columns": ["id", "name"] }
            }))
            .expect("a select permission parses"),
        );
    });

    for fixture in [
        "get_instructions_inherited_role.yaml",
        "list_stored_queries_inherited_role.yaml",
    ] {
        s.check_query_f(&format!("{CONTEXT}/{fixture}"), Transport::Http);
    }

    // It is listed what `user` is listed, context tools first.
    assert_eq!(listed_tools(&s, "manager"), listed_tools(&s, "user"));

    // No answer names the column: not the list, not a search that asks for
    // it in so many words, not the schema.
    let recalled = structured(
        &s,
        "manager",
        "recall_queries",
        json!({ "question": "which pets have we sold, by status", "limit": 20 }),
    );
    assert!(!recalled.to_string().contains("status"), "{recalled}");
    assert!(!recalled.to_string().contains("sold-pets"), "{recalled}");
    let schema = structured(&s, "manager", "describe_schema", json!({}));
    assert!(!schema.to_string().contains("status"), "{schema}");
    // And the tool does refuse `manager` the call the withheld example shows.
    let result = call(
        &s,
        "manager",
        "pets_lookup",
        json!({ "columns": ["id", "name"], "where": { "status": { "_eq": "sold" } }, "order_by": { "id": "asc" } }),
    );
    assert_eq!(result["isError"], json!(true), "{result}");

    // `user` is still served all three.
    let all = structured(&s, "user", "list_stored_queries", json!({}));
    assert_eq!(all["queries"].as_array().map(Vec::len), Some(3), "{all}");
}

#[test]
fn a_saved_query_tool_runs_without_its_nullable_arguments() {
    let s = served("mcp_context_nullable_variable");
    for fixture in [
        "saved_query_omitted_nullable_variable.yaml",
        "saved_query_missing_required_variable_rejected.yaml",
    ] {
        s.check_query_f(&format!("{CONTEXT}/{fixture}"), Transport::Http);
    }

    // An argument given as null is one that was not given, and one that is
    // given still limits.
    let all = structured(&s, "viewer", "pets_available", json!({ "limit": null }));
    assert_eq!(all["pet"].as_array().map(Vec::len), Some(3), "{all}");
    let two = structured(&s, "viewer", "pets_available", json!({ "limit": 2 }));
    assert_eq!(
        two,
        json!({ "pet": [{ "id": 1, "name": "Rex" }, { "id": 2, "name": "Milo" }] })
    );
    // No arguments at all is the same call.
    let (status, response) = s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "pets_available" }
        }),
        &as_role("viewer"),
    );
    assert_eq!(status, 200, "{response}");
    assert_eq!(response["result"]["structuredContent"], all, "{response}");
}

#[test]
fn context_tools_are_absent_without_a_context_section() {
    // The same deployment with the `context:` section taken out of mcp.yaml,
    // and so with no knowledge files: a `knowledge/` directory nothing serves
    // is refused at load.
    let s = Suite::new("mcp_context_absent").start();
    s.setup_v1q(&format!("{CONTEXT}/setup.yaml"));
    let (published, _) = SERVED_MCP
        .split_once("context:")
        .expect("the served mcp.yaml has a context section");
    s.set_mcp_metadata(serde_yaml::from_str::<McpMetadata>(published).expect("mcp.yaml parses"));

    assert_eq!(
        listed_tools(&s, "user"),
        ["pets_available", "pets_by_category", "pets_lookup"]
    );
    for tool in CONTEXT_TOOLS {
        assert_eq!(
            refusal(&s, "user", tool, json!({})),
            "unknown tool",
            "{tool} does not exist without a context section"
        );
    }

    // `initialize` says what it said before there were context tools.
    let (status, response) = s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "conformance", "version": "0" }
            }
        }),
        &[],
    );
    assert_eq!(status, 200, "{response}");
    assert_eq!(
        response["result"],
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "donat", "version": "0.1.0" }
        })
    );
}

#[test]
fn a_deployment_whose_tools_are_the_contract_describes_no_table() {
    // The served deployment with `data: false` under `context:`: a hosted
    // console's tables are its own workings, not its callers' data.
    let s = Suite::new("mcp_context_without_data").start();
    s.setup_v1q(&format!("{CONTEXT}/setup.yaml"));
    let without_data = SERVED_MCP.replace(
        "context:\n  permissions: [user, viewer]\n",
        "context:\n  permissions: [user, viewer]\n  data: false\n",
    );
    assert_ne!(
        without_data, SERVED_MCP,
        "the served mcp.yaml names its context roles"
    );
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&without_data).expect("mcp.yaml parses"),
    );
    for (rel, text) in SERVED_KNOWLEDGE {
        s.add_knowledge_file(rel, text);
    }

    for role in ["user", "viewer"] {
        // No model, column or relationship: not whole, not searched.
        assert_eq!(
            structured(&s, role, "describe_schema", json!({})),
            json!({ "schema": "" }),
            "{role}"
        );
        assert_eq!(
            structured(
                &s,
                role,
                "get_context",
                json!({ "question": "which pets are sold" })
            ),
            json!({ "strategy": "full", "schema": "" }),
            "{role}"
        );
    }
    // The rules and the worked examples are served as before, and the
    // published tools are still listed.
    let rules = structured(&s, "user", "get_instructions", json!({}));
    assert!(
        rules.to_string().contains("Pets are identified by id"),
        "{rules}"
    );
    let examples = structured(&s, "user", "list_stored_queries", json!({}));
    assert!(
        examples.to_string().contains("Which pets have we sold?"),
        "{examples}"
    );
    assert!(
        listed_tools(&s, "user")
            .iter()
            .any(|tool| tool == "pets_available")
    );

    s.teardown_v1q(&format!("{CONTEXT}/teardown.yaml"));
}

/// How many tables the large deployment has. Each is described in about 1,100
/// characters, so together they are well over what is served whole.
const WIDE_TABLES: usize = 40;

/// A deployment whose schema text is too long to serve whole: forty `stock_NN`
/// tables that `user` searches through one table tool each, and `ledger`,
/// which `user` may select and no tool is published for.
fn wide(suite: &str) -> Running {
    let s = Suite::new(suite).start();
    let mut sql =
        String::from("CREATE TABLE ledger (id INT PRIMARY KEY, payroll_total TEXT NOT NULL);\n");
    let select = |role: &str, columns: Json| json!({ "role": role, "permission": { "filter": {}, "columns": columns } });
    let mut tables = vec![json!({
        "table": { "schema": "public", "name": "ledger" },
        "select_permissions": [select("user", json!("*"))]
    })];
    let mut table_tools = Vec::new();
    for n in 0..WIDE_TABLES {
        let table = format!("stock_{n:02}");
        sql.push_str(&format!(
            "CREATE TABLE {table} (id INT PRIMARY KEY, sku TEXT NOT NULL, quantity INT NOT NULL, \
             warehouse TEXT, reorder_level INT, supplier TEXT, received_on DATE, notes TEXT);\n"
        ));
        let comment = |what: &str| {
            json!({ "comment": format!(
                "The {what} of one stock line in depot {n:02}, kept by the depot clerk and corrected at each stocktake"
            ) })
        };
        // `auditor` holds a permission on one depot and is published its tool,
        // so its schema is one table: small enough to be served whole.
        let mut select_permissions = vec![select("user", json!("*"))];
        let mut permissions = vec!["user"];
        if n == 0 {
            select_permissions.push(select("auditor", json!(["id", "sku"])));
            permissions.push("auditor");
        }
        tables.push(json!({
            "table": { "schema": "public", "name": table },
            "configuration": {
                "comment": format!("Stock lines of depot {n:02}"),
                "column_config": {
                    "sku": comment("article code"),
                    "quantity": comment("counted quantity"),
                    "warehouse": comment("shelf location"),
                    "reorder_level": comment("reorder threshold"),
                    "supplier": comment("usual supplier"),
                    "received_on": comment("last delivery date"),
                    "notes": comment("free remarks")
                }
            },
            "select_permissions": select_permissions
        }));
        table_tools.push(json!({
            "table": { "schema": "public", "name": table },
            "operations": [{
                "operation": "query",
                "name": format!("search_{table}"),
                "description": format!("Search the stock lines of depot {n:02}."),
                "permissions": permissions
            }]
        }));
    }

    postgres::Client::connect(s.db_url(), postgres::NoTls)
        .expect("connect to the suite database")
        .batch_execute(&sql)
        .expect("create the stock tables");
    s.edit_metadata(|metadata| {
        let source = metadata
            .sources
            .iter_mut()
            .find(|source| source.name == "default")
            .expect("default source");
        for table in tables {
            source
                .tables
                .push(serde_json::from_value(table).expect("a table entry parses"));
        }
    });
    s.set_mcp_metadata(
        serde_json::from_value::<McpMetadata>(json!({
            "table_tools": table_tools,
            "context": { "permissions": ["user", "auditor"] }
        }))
        .expect("mcp metadata parses"),
    );
    s
}

#[test]
fn get_context_searches_a_large_schema() {
    let s = wide("mcp_context_wide");

    let described = call(&s, "user", "describe_schema", json!({}));
    assert_eq!(described["isError"], json!(false), "{described}");
    let schema = described["structuredContent"].clone();
    let text = schema["schema"].as_str().expect("the schema is text");
    assert!(
        text.chars().count() > 30_000,
        "the deployment must be too large to serve whole: {} characters",
        text.chars().count()
    );
    // What the result ceiling is held against is the result as it is sent:
    // the object, and the object again as a string. For this text that is a
    // little over twice its size — the figure the decision record quotes.
    assert_eq!(text.len(), 42_519);
    assert_eq!(
        serde_json::to_string(&described)
            .expect("a result encodes")
            .len(),
        86_581
    );
    assert!(
        !text.contains("ledger"),
        "an unpublished table is described"
    );

    let search = |arguments: Json| -> Vec<Json> {
        let result = structured(&s, "user", "get_context", arguments);
        assert_eq!(result["strategy"], json!("search"), "{result}");
        assert!(result.get("schema").is_none(), "{result}");
        result["results"]
            .as_array()
            .expect("results are a list")
            .clone()
    };

    // Five results unless asked otherwise, each a whole schema item.
    let results = search(json!({ "question": "reorder threshold of a stock line" }));
    assert_eq!(results.len(), 5, "{results:?}");
    for item in &results {
        let mut keys: Vec<&str> = item
            .as_object()
            .expect("an item is an object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "data_type",
                "expression",
                "is_calculated",
                "item_name",
                "item_type",
                "model_name",
                "text"
            ],
            "{item}"
        );
        // Every result is in the caller's view: a table published to it.
        let model = item["model_name"].as_str().expect("model_name");
        assert!(model.starts_with("stock_"), "{item}");
        assert_eq!(item["is_calculated"], json!(false));
    }
    // The column the question describes outranks everything else, and equal
    // scores are ordered by type, then model, then item.
    assert_eq!(results[0]["item_type"], json!("column"));
    assert_eq!(results[0]["item_name"], json!("reorder_level"));
    assert_eq!(results[0]["model_name"], json!("stock_00"));
    assert_eq!(results[0]["data_type"], json!("int4"));
    assert_eq!(
        results[0]["text"],
        json!(
            "Column 'reorder_level' (int4) in model 'stock_00': The reorder threshold of one stock line in depot 00, kept by the depot clerk and corrected at each stocktake."
        )
    );
    assert_eq!(results[1]["model_name"], json!("stock_01"));

    // `limit` bounds the answer.
    assert_eq!(
        search(json!({ "question": "stock line", "limit": 1 })).len(),
        1
    );
    assert_eq!(
        search(json!({ "question": "stock line", "limit": 20 })).len(),
        20
    );

    // `item_type` and `model_name` are filters.
    let models =
        search(json!({ "question": "stock lines of a depot", "item_type": "model", "limit": 20 }));
    assert_eq!(models.len(), 20);
    assert!(
        models
            .iter()
            .all(|item| item["item_type"] == json!("model")),
        "{models:?}"
    );
    assert!(
        models[0]["text"].as_str().expect("text").starts_with(
            "Model 'stock_00': Stock lines of depot 00. Columns: id (int4), sku (text), "
        ),
        "{}",
        models[0]
    );
    let one = search(json!({ "question": "stock line", "model_name": "stock_07", "limit": 20 }));
    assert!(!one.is_empty());
    assert!(
        one.iter()
            .all(|item| item["model_name"] == json!("stock_07")),
        "{one:?}"
    );
    let both = search(json!({
        "question": "supplier", "model_name": "stock_07", "item_type": "column"
    }));
    assert_eq!(both.len(), 1, "{both:?}");
    assert_eq!(both[0]["item_name"], json!("supplier"));

    // A table outside the view is a name that matches nothing — the answer an
    // unknown name gets — whether it is asked for by name or by its content.
    assert!(search(json!({ "question": "stock line", "model_name": "ledger" })).is_empty());
    assert!(search(json!({ "question": "stock line", "model_name": "no_such_table" })).is_empty());
    assert!(search(json!({ "question": "ledger payroll_total" })).is_empty());
    // No relationship is declared, so the filter leaves nothing.
    assert!(search(json!({ "question": "stock line", "item_type": "relationship" })).is_empty());

    // The switch is per role: `auditor` reaches one table and is served it whole.
    let small = structured(
        &s,
        "auditor",
        "get_context",
        json!({ "question": "stock line" }),
    );
    assert_eq!(small["strategy"], json!("full"), "{small}");
    assert_eq!(
        small["schema"],
        json!(
            "### Model: stock_00 — Stock lines of depot 00\n  Primary key: id\n  Columns:\n    - id (int4) NOT NULL PRIMARY KEY\n    - sku (text) — The article code of one stock line in depot 00, kept by the depot clerk and corrected at each stocktake NOT NULL\n"
        )
    );
}
