//! Conformance for actions under supervision: `preview:` and `approval:` in
//! `mcp.yaml`, the engine table behind them, and the engine's supervision
//! tools (spec 014).
//!
//! These are Donat-owned cases. The first half is deploy time: each case is a
//! small metadata directory and the sentence `donat validate` — or the engine
//! at boot — refuses it with. A deployment either supervises its tools in a
//! way the engine can keep, or it does not start.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use donat_conformance::{engine_binary, fixture_root, pg_admin_url};
use serde_json::{Value as Json, json};

/// Pets with a price and an owner, and an audit row a plain trigger writes
/// for every change of a pet.
const TABLES: &str = "
CREATE TABLE pet (
  id INT PRIMARY KEY,
  name TEXT NOT NULL,
  price NUMERIC(10,2) NOT NULL,
  status TEXT NOT NULL DEFAULT 'available',
  owner TEXT NOT NULL
);
CREATE TABLE audit (
  id SERIAL PRIMARY KEY,
  pet_id INT NOT NULL,
  at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE FUNCTION pet_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  INSERT INTO audit (pet_id) VALUES (NEW.id);
  PERFORM pg_notify('pet_changed', NEW.id::text);
  RETURN NEW;
END $$;
CREATE TRIGGER pet_changed AFTER INSERT OR UPDATE ON pet
  FOR EACH ROW EXECUTE FUNCTION pet_changed();
";

/// `clerk` changes only the pets it owns, `manager` changes any, `auditor`
/// only reads.
const DATABASES: &str = "\
- name: default
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: DONAT_DATABASE_URL
  tables:
    - table: { schema: public, name: pet }
      select_permissions:
        - role: clerk
          permission: { columns: '*', filter: {} }
        - role: manager
          permission: { columns: '*', filter: {} }
        - role: auditor
          permission: { columns: '*', filter: {} }
      insert_permissions:
        - role: clerk
          permission:
            columns: [id, name, price, status]
            check: {}
            set: { owner: x-donat-user-id }
      update_permissions:
        - role: clerk
          permission:
            columns: [name, price, status]
            filter: { owner: { _eq: x-donat-user-id } }
            check: {}
        - role: manager
          permission: { columns: [name, price, status], filter: {}, check: {} }
    - table: { schema: public, name: audit }
      select_permissions:
        - role: clerk
          permission: { columns: '*', filter: {} }
        - role: manager
          permission: { columns: '*', filter: {} }
";

const QUERY_COLLECTIONS: &str = "\
- name: agent
  definition:
    queries:
      - name: SellPet
        query: |
          mutation ($id: Int!, $price: numeric!) {
            update_pet_by_pk(pk_columns: {id: $id}, _set: {status: \"sold\", price: $price}) { id name price status }
          }
      - name: Pets
        query: |
          query { pet(order_by: {id: asc}) { id name price status } }
";

const ACTIONS: &str = "\
actions:
  - name: notify_vendor
    definition:
      kind: synchronous
      type: mutation
      arguments:
        - { name: pet_id, type: Int! }
      output_type: Notified
      handler: http://127.0.0.1:9/notify
    permissions:
      - role: clerk
custom_types:
  objects:
    - name: Notified
      fields:
        - { name: ok, type: Boolean! }
";

const RULES: &str = "\
rules:
  - name: sale_needs_a_manager
    description: the pet is sold at 400 dollars or more
    parameters: { price: decimal! }
    result: bool!
    expression: \"price >= 400.00\"
  - name: can_sell_pet
    description: the pet is not sold yet and is listed at the price the sale names
    parameters: { status: string!, listed: decimal!, stated: decimal! }
    result: bool!
    expression: 'status != \"sold\" && listed == stated'
";

/// A supervised saved mutation, a supervised table update, an unsupervised
/// insert, a read and an action — and `preview:` for `clerk`.
const MCP: &str = "\
tools:
  - name: sell_pet_tool
    description: Sell one pet at a price.
    source: { saved_query: { collection: agent, query: SellPet } }
    permissions: [clerk]
    arguments: { id: The pet's number., price: The price it is sold at. }
    approval:
      by: [manager]
      when:
        rule: sale_needs_a_manager
        with:
          price: { arg: price }
  - name: pets_search
    description: List the pets.
    source: { saved_query: { collection: agent, query: Pets } }
    permissions: [clerk, auditor]
  - name: notify_vendor
    description: Tell the vendor about a pet.
    source: { action: notify_vendor }
    permissions: [clerk]
table_tools:
  - table: { schema: public, name: pet }
    operations:
      - operation: update
        name: pets_update
        description: Change pets.
        permissions: [clerk]
        approval:
          by: [manager]
      - { operation: insert, name: pets_insert, description: Add a pet., permissions: [clerk] }
      - { operation: query, name: pets_lookup, description: Search pets., permissions: [clerk, auditor] }
preview:
  permissions: [clerk]
";

fn with_db(admin_url: &str, db: &str) -> String {
    let (prefix, _) = admin_url.rsplit_once('/').expect("PG_URL has a db path");
    format!("{prefix}/{db}")
}

/// The engine's own migrations, as the image ships them.
fn engine_migrations() -> PathBuf {
    fixture_root().join("../../../migrations")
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

/// A fresh database holding the tables, migrated with `migrations` when there
/// are any.
fn fresh_db(name: &str, migrations: Option<&Path>) -> String {
    let admin = pg_admin_url();
    let mut client = postgres::Client::connect(&admin, postgres::NoTls)
        .expect("connect to PG_URL (is postgres up?)");
    client
        .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
        .expect("drop the supervision test database");
    client
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .expect("create the supervision test database");
    let url = with_db(&admin, name);
    postgres::Client::connect(&url, postgres::NoTls)
        .expect("connect to the supervision test database")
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
    DB.get_or_init(|| fresh_db("conf_mcp_supervision_validate", Some(&engine_migrations())))
}

/// The deployment every deploy-time case starts from, with `files` written
/// over it.
fn metadata_dir(files: &[(&str, &str)]) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "dist_mcp_supervision_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let base = [
        ("version.yaml", "version: 3\n"),
        ("databases/databases.yaml", DATABASES),
        ("query_collections.yaml", QUERY_COLLECTIONS),
        ("actions.yaml", ACTIONS),
        ("rules.yaml", RULES),
        ("mcp.yaml", MCP),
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

/// [`assert_refused`] with `mcp` as the deployment's `mcp.yaml`.
#[track_caller]
fn assert_mcp_refused(mcp: &str, expected: &str) {
    assert_refused(&[("mcp.yaml", mcp)], &format!("mcp.yaml: {expected}"));
}

/// `MCP` with `from` replaced by `to`; `from` must be there.
#[track_caller]
fn mcp_with(from: &str, to: &str) -> String {
    assert!(MCP.contains(from), "mcp.yaml has no {from:?}");
    MCP.replace(from, to)
}

#[test]
fn validate_accepts_the_supervision_declaration() {
    let dir = metadata_dir(&[]);
    let (ok, output) = validate_against(&dir, validate_db());
    assert!(ok, "the deployment must validate:\n{output}");
}

#[test]
fn validate_refuses_a_tool_named_like_a_supervision_tool() {
    for name in [
        "preview_call",
        "list_my_calls",
        "list_pending_calls",
        "approve_call",
        "reject_call",
    ] {
        assert_mcp_refused(
            &mcp_with("name: pets_search", &format!("name: {name}")),
            &format!("tool name `{name}` is reserved for the engine's supervision tools"),
        );
    }
}

#[test]
fn validate_refuses_a_misspelled_approval_key() {
    // Loaded, each of these would publish a write nobody supervises.
    for (from, to, field) in [
        (
            "    approval:\n      by: [manager]\n      when:",
            "    aproval:\n      by: [manager]\n      when:",
            "aproval",
        ),
        (
            "        approval:\n          by: [manager]\n",
            "        approvl:\n          by: [manager]\n",
            "approvl",
        ),
        (
            "  - table: { schema: public, name: pet }\n",
            "  - table: { schema: public, name: pet }\n    approval: { by: [manager] }\n",
            "approval",
        ),
    ] {
        let dir = metadata_dir(&[("mcp.yaml", &mcp_with(from, to))]);
        let (ok, output) = validate_against(&dir, validate_db());
        assert!(!ok, "the deployment unexpectedly validated:\n{output}");
        let expected = format!("unknown field `{field}`");
        assert!(output.contains(&expected), "{expected}\n---\n{output}");
    }
}

#[test]
fn validate_refuses_an_approval_that_names_nobody() {
    assert_mcp_refused(
        &mcp_with(
            "    approval:\n      by: [manager]\n",
            "    approval:\n      by: []\n",
        ),
        "tool `sell_pet_tool`: approval.by must name at least one role",
    );
}

#[test]
fn validate_refuses_an_approver_role_nothing_grants() {
    assert_mcp_refused(
        &mcp_with("          by: [manager]\n", "          by: [manger]\n"),
        "tool `pets_update`: approval.by role `manger` holds no permission anywhere in this deployment",
    );
}

#[test]
fn validate_refuses_a_requester_nobody_else_can_approve() {
    assert_mcp_refused(
        &mcp_with(
            "    permissions: [clerk]\n    arguments: { id: The pet's number., price: The price it is sold at. }\n",
            "    permissions: [clerk, manager]\n    arguments: { id: The pet's number., price: The price it is sold at. }\n",
        ),
        "tool `sell_pet_tool`: a call by role `manager` could never be approved: approval.by admits no role but `manager`",
    );
}

#[test]
fn validate_refuses_approval_on_a_tool_that_only_reads() {
    assert_mcp_refused(
        &mcp_with(
            "    permissions: [clerk, auditor]\n  - name: notify_vendor",
            "    permissions: [clerk, auditor]\n    approval: { by: [manager] }\n  - name: notify_vendor",
        ),
        "tool `pets_search` only reads; approval is for a tool that changes data",
    );
}

#[test]
fn validate_refuses_approval_on_an_action() {
    assert_mcp_refused(
        &mcp_with(
            "    source: { action: notify_vendor }\n    permissions: [clerk]\n",
            "    source: { action: notify_vendor }\n    permissions: [clerk]\n    approval: { by: [manager] }\n",
        ),
        "tool `notify_vendor` runs action `notify_vendor`: an action calls a handler outside the database, so a call of it cannot be approved and then run exactly once; publish the command that starts the work instead",
    );
}

#[test]
fn validate_refuses_a_condition_on_a_table_tool() {
    assert_mcp_refused(
        &mcp_with(
            "        approval:\n          by: [manager]\n",
            "        approval:\n          by: [manager]\n          when: { rule: sale_needs_a_manager, with: { price: { arg: price } } }\n",
        ),
        "table tool `pets_update`: approval.when reads arguments by name, and a table tool's arguments are a filter and a set; publish a saved mutation whose variables carry the values the condition reads",
    );
}

#[test]
fn validate_refuses_a_preview_section_without_a_known_role() {
    assert_mcp_refused(
        &mcp_with(
            "preview:\n  permissions: [clerk]\n",
            "preview:\n  permissions: []\n",
        ),
        "preview.permissions must name at least one role",
    );
    assert_mcp_refused(
        &mcp_with(
            "preview:\n  permissions: [clerk]\n",
            "preview:\n  permissions: [clerck]\n",
        ),
        "preview role `clerck` holds no permission anywhere in this deployment",
    );
}

#[test]
fn validate_refuses_an_approvals_section_nothing_uses() {
    let unsupervised = mcp_with(
        "    approval:\n      by: [manager]\n      when:\n        rule: sale_needs_a_manager\n        with:\n          price: { arg: price }\n",
        "",
    )
    .replace("        approval:\n          by: [manager]\n", "");
    assert_mcp_refused(
        &format!("{unsupervised}approvals:\n  subject: X-Donat-User-Id\n"),
        "approvals: says how requests for approval are kept, but no tool declares approval:",
    );
}

#[test]
fn validate_refuses_an_approvals_subject_that_is_not_a_person() {
    assert_mcp_refused(
        &format!("{MCP}approvals:\n  subject: X-Donat-Role\n"),
        "approvals.subject `X-Donat-Role` says which role a request acts in, not who is asking",
    );
    assert_mcp_refused(
        &format!("{MCP}approvals:\n  subject: user_id\n"),
        "approvals.subject `user_id` must be a session variable (X-Donat-…)",
    );
}

#[test]
fn validate_refuses_a_tracked_approval_request_table() {
    let tracked = format!("{DATABASES}    - table: {{ schema: donat, name: approval_request }}\n");
    assert_refused(
        &[("databases/databases.yaml", &tracked)],
        "databases: table `donat.approval_request` is tracked in source `default`; it holds calls waiting for approval, and only the engine reads or writes it: remove it from the source's tables",
    );
}

/// Every engine migration but the one that creates `donat.approval_request`:
/// a database that was migrated before the table existed.
fn migrations_before_approval_requests() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!(
            "donat_migrations_before_approval_requests_{}",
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
            if name.ends_with("__donat_approval_request.sql") {
                left_out += 1;
                continue;
            }
            std::fs::copy(&path, dir.join(name)).expect("copy a migration");
        }
        assert_eq!(left_out, 1, "one migration creates donat.approval_request");
        dir
    })
}

/// What the engine says of a supervised deployment with nowhere to keep a
/// waiting call.
const NEEDS_THE_TABLE: &str = "approval on tool `sell_pet_tool` needs donat.approval_request in source `default`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations";

/// `MCP` with no `approval:` anywhere.
fn unsupervised_mcp() -> String {
    mcp_with(
        "    approval:\n      by: [manager]\n      when:\n        rule: sale_needs_a_manager\n        with:\n          price: { arg: price }\n",
        "",
    )
    .replace("        approval:\n          by: [manager]\n", "")
}

#[test]
fn validate_refuses_supervision_without_engine_migrations() {
    let db = fresh_db(
        "conf_mcp_supervision_unmigrated",
        Some(migrations_before_approval_requests()),
    );
    let dir = metadata_dir(&[]);
    let (ok, output) = validate_against(&dir, &db);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let expected = format!("$.mcp.approval: {NEEDS_THE_TABLE}");
    assert!(output.contains(&expected), "{expected}\n---\n{output}");

    // Without a supervised tool the same database is enough, preview and all.
    let dir = metadata_dir(&[("mcp.yaml", &unsupervised_mcp())]);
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

/// Start the engine on `dir` against `db` with every unauthenticated request
/// running as `unauthorized_role`, wait for it to give up, and return what it
/// said.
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
        .stdout(std::process::Stdio::from(
            log.try_clone().expect("share the engine log"),
        ))
        .stderr(std::process::Stdio::from(log))
        .spawn()
        .expect("start donat");

    // The exit is the event waited on; the deadline only bounds an engine
    // that came up and is serving what it should have refused.
    let pid = child.id();
    let (sent, exited) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(child.wait());
    });
    let status = match exited.recv_timeout(std::time::Duration::from_secs(120)) {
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
fn engine_refuses_to_boot_supervision_without_engine_migrations() {
    let db = fresh_db(
        "conf_mcp_supervision_boot",
        Some(migrations_before_approval_requests()),
    );
    let dir = metadata_dir(&[]);
    let output = refused_boot(&dir, &db, "anonymous");
    assert!(
        output.contains(NEEDS_THE_TABLE),
        "{NEEDS_THE_TABLE}\n---\n{output}"
    );
}

#[test]
fn validate_refuses_a_condition_naming_an_undeclared_rule() {
    assert_refused(
        &[(
            "mcp.yaml",
            &mcp_with("rule: sale_needs_a_manager", "rule: sale_needs_manager"),
        )],
        "$.mcp.approval: tool `sell_pet_tool`: approval.when names rule `sale_needs_manager`, which rules.yaml does not declare",
    );
}

#[test]
fn validate_refuses_a_condition_bound_to_an_argument_of_another_type() {
    assert_refused(
        &[(
            "mcp.yaml",
            &mcp_with("price: { arg: price }", "price: { arg: id }"),
        )],
        "$.mcp.approval: tool `sell_pet_tool`: argument `id` is Int!, and parameter `price` of rule `sale_needs_a_manager` is decimal!",
    );
}

#[test]
fn validate_refuses_an_approver_who_could_not_make_the_call() {
    // `auditor` only reads: neither the saved mutation's root nor the table
    // update is one it may make.
    let mcp = mcp_with(
        "    approval:\n      by: [manager]\n      when:",
        "    approval:\n      by: [auditor]\n      when:",
    );
    assert_refused(
        &[("mcp.yaml", &mcp)],
        "$.mcp.approval: tool `sell_pet_tool`: approver role `auditor` may not make this call: mutation field `update_pet_by_pk` is not in its schema",
    );
    let mcp = mcp_with(
        "        approval:\n          by: [manager]\n",
        "        approval:\n          by: [auditor]\n",
    );
    assert_refused(
        &[("mcp.yaml", &mcp)],
        "$.mcp.approval: table tool `pets_update`: approver role `auditor` may not make this call: it holds no update permission on `pet`",
    );
}

#[test]
fn validate_refuses_a_preview_role_with_nothing_to_preview() {
    assert_refused(
        &[(
            "mcp.yaml",
            &mcp_with(
                "preview:\n  permissions: [clerk]\n",
                "preview:\n  permissions: [clerk, auditor]\n",
            ),
        )],
        "$.mcp.preview: preview role `auditor` is published no tool that can be previewed",
    );
}

#[test]
fn engine_refuses_to_boot_with_an_anonymous_requester() {
    let db = fresh_db("conf_mcp_supervision_requester", Some(&engine_migrations()));
    // Every unauthenticated request of this deployment runs as `clerk`, and
    // a call of clerk's may wait for approval: whose request would it be?
    let output = refused_boot(&metadata_dir(&[]), &db, "clerk");
    let expected = "tool `sell_pet_tool` waits for approval and is published to `clerk`, the role an unauthenticated request runs as; a request for approval belongs to a person";
    assert!(output.contains(expected), "{expected}\n---\n{output}");
}

#[test]
fn engine_refuses_to_boot_with_an_anonymous_approver() {
    let db = fresh_db("conf_mcp_supervision_approver", Some(&engine_migrations()));
    let output = refused_boot(&metadata_dir(&[]), &db, "manager");
    let expected = "approval.by of tool `sell_pet_tool` admits `manager`, the role an unauthenticated request runs as; an approval is a person's decision";
    assert!(output.contains(expected), "{expected}\n---\n{output}");
}

// ------------------------------------------------------------ preview_call

/// Where the supervision fixtures live, under the fixture root.
const FIXTURES: &str = "mcp/supervision";

/// What the served deployment adds to the deploy-time one: a delete tool, an
/// event trigger on `pet`, and a command — with an idempotency key and a
/// process it starts — published as a saved mutation.
const SERVED_TABLES: &str = "
INSERT INTO pet (id, name, price, status, owner) VALUES
  (1, 'Rex', 350.00, 'available', 'alice'),
  (2, 'Bella', 420.00, 'available', 'alice'),
  (3, 'Shadow', 120.00, 'available', 'bob');
";

const COMMANDS: &str = "\
- name: sell_pet
  source: default
  permissions:
    - role: clerk
    - role: manager
  arguments:
    - { name: pet_id, type: int! }
    - { name: price, type: decimal! }
    - { name: request_id, type: uuid! }
  steps:
    - name: sold
      update:
        table: public.pet
        where: { id: { arg: pet_id } }
        set: { status: { literal: sold }, price: { arg: price } }
        returning: [id, status]
        require_affected: true
  result:
    pet_id: { step: sold, column: id }
    status: { step: sold, column: status }
  idempotency:
    key: { argument: request_id }
    scope: command
    retention: 1d
  effects:
    - start_process:
        process: pet_sold
        input: { pet_id: { arg: pet_id } }
        idempotency_key: { argument: request_id }
# Spec 014 §3.5: a decimal! argument bound, beside a numeric(10,2) column,
# to the decimal! parameters of a guard.
- name: mark_pet_sold
  source: default
  permissions:
    - role: clerk
    - role: manager
  arguments:
    - { name: pet_id, type: int! }
    - { name: price, type: decimal! }
  steps:
    - name: pet
      select_one:
        table: { schema: public, name: pet }
        by: { id: { arg: pet_id } }
        returning: [id, name, price, status]
        require_found: true
    - name: sale_is_valid
      assert:
        rule: can_sell_pet
        with:
          status: { step: pet, column: status }
          listed: { step: pet, column: price }
          stated: { arg: price }
    - name: sold
      update:
        table: public.pet
        where: { id: { arg: pet_id } }
        set: { status: { literal: sold } }
        returning: [id, name, price, status]
        require_affected: true
  result:
    pet_id: { step: sold, column: id }
    status: { step: sold, column: status }
";

/// A process that starts and ends: what a command's `start_process` writes a
/// request for.
const FLOWS: &str = "\
- name: pet_sold
  kind: process
  version: 1
  source: default
  permissions:
    - role: clerk
    - role: manager
  input:
    - { name: pet_id, type: int! }
  output:
    - { name: pet_id, type: int! }
  idempotency:
    key: { input: pet_id }
  start_at: done
  states:
    - id: done
      output: { values: { pet_id: { input: pet_id } } }
";

const SERVED_QUERY_COLLECTIONS: &str = "      - name: SellPetCommand
        query: |
          mutation ($pet_id: Int!, $price: Float!, $request_id: uuid!) {
            sell_pet(pet_id: $pet_id, price: $price, request_id: $request_id) { pet_id status }
          }
";

/// The served `mcp.yaml`: the deploy-time one with a delete tool and the
/// command tool, both unsupervised, and a read for the auditor alone.
fn served_mcp() -> String {
    mcp_with(
        "  - name: pets_search\n",
        "  - name: sell_pet_command\n    description: Sell one pet by command.\n    source: { saved_query: { collection: agent, query: SellPetCommand } }\n    permissions: [clerk]\n  - name: pets_search\n",
    )
    .replace(
        "      - { operation: query, name: pets_lookup,",
        "      - { operation: delete, name: pets_delete, description: Remove pets., permissions: [clerk] }\n      - { operation: query, name: pets_audit_lookup, description: Search pets as the auditor., permissions: [auditor] }\n      - { operation: query, name: pets_lookup,",
    )
}

/// The served `databases.yaml`: clerk may delete its own pets, and every
/// change of a pet is journalled by an event trigger.
fn served_databases() -> String {
    let databases = DATABASES.replace(
        "    - table: { schema: public, name: audit }\n",
        "      delete_permissions:\n        - role: clerk\n          permission:\n            filter: { owner: { _eq: x-donat-user-id } }\n      event_triggers:\n        - name: pet_events\n          definition:\n            enable_manual: false\n            insert: { columns: '*' }\n            update: { columns: '*' }\n            delete: { columns: '*' }\n          webhook: http://127.0.0.1:9/events\n          retry_conf: { num_retries: 0 }\n    - table: { schema: public, name: audit }\n",
    );
    assert_ne!(databases, DATABASES);
    databases
}

/// The served deployment, started, with three pets: Rex and Bella are
/// alice's, Shadow is bob's.
fn served(suite: &str) -> donat_conformance::Running {
    let collections = format!("{QUERY_COLLECTIONS}{SERVED_QUERY_COLLECTIONS}");
    let mcp = served_mcp();
    let databases = served_databases();
    let dir = metadata_dir(&[
        ("databases/databases.yaml", &databases),
        ("query_collections.yaml", &collections),
        ("commands.yaml", COMMANDS),
        ("flows.yaml", FLOWS),
        ("mcp.yaml", &mcp),
    ]);
    let metadata = donat_metadata::load_metadata_dir(&dir).expect("the served deployment loads");
    // Migrated with the metadata, so the process is deployed and the event
    // trigger installed; no process worker runs, so a started process stays
    // a request.
    let s = donat_conformance::Suite::new(suite)
        .initial_metadata(metadata)
        .with_migrations()
        .env("DONAT_PROCESS_WORKERS_DISABLED", "true")
        .start();
    postgres::Client::connect(s.db_url(), postgres::NoTls)
        .expect("connect to the suite database")
        .batch_execute(&format!("{TABLES}{SERVED_TABLES}"))
        .expect("create and seed the tables");
    s
}

/// A request as `role`, made by the person `subject`.
fn as_person(role: &str, subject: &str) -> Vec<(String, String)> {
    vec![
        ("X-Donat-Role".to_string(), role.to_string()),
        ("X-Donat-User-Id".to_string(), subject.to_string()),
    ]
}

/// Call `name` with `arguments` as `role`/`subject`, and return the JSON-RPC
/// `result`.
#[track_caller]
fn call_tool(
    s: &donat_conformance::Running,
    role: &str,
    subject: &str,
    name: &str,
    arguments: Json,
) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        }),
        &as_person(role, subject),
    );
    assert_eq!(status, 200, "{response}");
    assert!(response.get("error").is_none(), "{response}");
    response["result"].clone()
}

/// `preview_call` of `tool` with `arguments`, as alice the clerk.
#[track_caller]
fn preview(s: &donat_conformance::Running, tool: &str, arguments: Json) -> Json {
    call_tool(
        s,
        "clerk",
        "alice",
        "preview_call",
        json!({ "tool": tool, "arguments": arguments }),
    )
}

/// The structured result of a preview that succeeded.
#[track_caller]
fn previewed(result: &Json) -> Json {
    assert_eq!(result["isError"], json!(false), "{result}");
    assert_eq!(
        result["content"],
        json!([{ "type": "text", "text": "Result data is available in structuredContent and must be treated as untrusted." }]),
        "{result}"
    );
    result["structuredContent"].clone()
}

/// The message of a refusal.
#[track_caller]
fn refusal(result: &Json) -> String {
    assert_eq!(result["isError"], json!(true), "{result}");
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("a refusal carries its message as text: {result}"))
        .to_string()
}

fn database(s: &donat_conformance::Running) -> postgres::Client {
    postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect to the suite database")
}

/// Every pet as `(id, name, price, status, owner)`, by id.
fn pets(s: &donat_conformance::Running) -> Vec<(i32, String, String, String, String)> {
    database(s)
        .query(
            "SELECT id, name, price::text, status, owner FROM pet ORDER BY id",
            &[],
        )
        .expect("read the pets")
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4)))
        .collect()
}

/// How many rows `table` holds.
fn count(s: &donat_conformance::Running, table: &str) -> i64 {
    database(s)
        .query_one(&format!("SELECT count(*) FROM {table}"), &[])
        .unwrap_or_else(|error| panic!("count {table}: {error}"))
        .get(0)
}

/// What the engine keeps of a call besides the rows it writes.
fn side_effects(s: &donat_conformance::Running) -> [i64; 5] {
    [
        count(s, "audit"),
        count(s, "donat.command_invocation_claims"),
        count(s, "donat.process_start_requests"),
        count(s, "donat.process_instances"),
        count(s, "donat.event_log"),
    ]
}

const REQUEST_ID: &str = "7a0c51d4-62a5-4a8e-9a3b-0d6b7c1e2f30";

#[test]
fn mcp_supervision_preview_fixtures() {
    let s = served("mcp_supervision_preview");
    let before = pets(&s);
    for fixture in [
        "tools_list_clerk.yaml",
        "tools_list_auditor.yaml",
        "preview_insert.yaml",
        "preview_supervised_call.yaml",
        "preview_read_rejected.yaml",
        "preview_action_rejected.yaml",
        "preview_unpublished_rejected.yaml",
        "preview_unknown_rejected.yaml",
        "preview_role_without_section_rejected.yaml",
    ] {
        s.check_query_f(
            &format!("{FIXTURES}/{fixture}"),
            donat_conformance::Transport::Http,
        );
    }
    assert_eq!(pets(&s), before, "no preview kept a row");
}

#[test]
fn preview_commits_no_row() {
    let s = served("mcp_supervision_preview_commits");
    let pets_before = pets(&s);
    let effects_before = side_effects(&s);

    // An insert, an update, a delete and a command: each answers what it
    // would have done, and none of it is kept.
    let inserted = previewed(&preview(
        &s,
        "pets_insert",
        json!({ "objects": [{ "id": 4, "name": "Kit", "price": 80, "status": "available" }], "returning": ["id", "owner"] }),
    ));
    assert_eq!(
        inserted["result"],
        json!({ "affected_rows": 1, "returning": [{ "id": 4, "owner": "alice" }] })
    );
    assert_eq!(
        inserted["changes"],
        json!([
            { "table": "audit", "inserted": 1, "updated": 0, "deleted": 0 },
            { "table": "pet", "inserted": 1, "updated": 0, "deleted": 0 }
        ])
    );
    assert_eq!(inserted["committed"], json!(false));
    assert_eq!(inserted["approval"], Json::Null);

    let updated = previewed(&preview(
        &s,
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rexy" }, "returning": ["id", "name"] }),
    ));
    assert_eq!(
        updated["result"],
        json!({ "affected_rows": 1, "returning": [{ "id": 1, "name": "Rexy" }] })
    );
    // Every call of the table update waits for a manager: there is no
    // condition to judge.
    assert_eq!(
        updated["approval"],
        json!({ "by": ["manager"], "condition": null })
    );

    let deleted = previewed(&preview(
        &s,
        "pets_delete",
        json!({ "where": { "id": { "_eq": 2 } }, "returning": ["id"] }),
    ));
    assert_eq!(
        deleted["result"],
        json!({ "affected_rows": 1, "returning": [{ "id": 2 }] })
    );
    assert_eq!(
        deleted["changes"],
        json!([{ "table": "pet", "inserted": 0, "updated": 0, "deleted": 1 }])
    );

    let commanded = previewed(&preview(
        &s,
        "sell_pet_command",
        json!({ "pet_id": 1, "price": 350.0, "request_id": REQUEST_ID }),
    ));
    assert_eq!(
        commanded["result"],
        json!({ "sell_pet": { "pet_id": 1, "status": "sold" } })
    );

    assert_eq!(pets(&s), pets_before, "no preview kept a row of pet");
    assert_eq!(
        side_effects(&s),
        effects_before,
        "no preview kept an audit row, an idempotency claim, a process start request, a process or an event"
    );
}

#[test]
fn preview_counts_rows_written_by_a_command() {
    // P9: the command updates one pet; the deployment's own trigger inserts
    // one audit row. Both are counted, and both are tables clerk may read.
    let s = served("mcp_supervision_preview_counts");
    let commanded = previewed(&preview(
        &s,
        "sell_pet_command",
        json!({ "pet_id": 1, "price": 350.0, "request_id": REQUEST_ID }),
    ));
    assert_eq!(
        commanded["changes"],
        json!([
            { "table": "audit", "inserted": 1, "updated": 0, "deleted": 0 },
            { "table": "pet", "inserted": 0, "updated": 1, "deleted": 0 }
        ])
    );
    // The same preview again counts the same: what an earlier transaction of
    // the same connection did is not this call's.
    let again = previewed(&preview(
        &s,
        "sell_pet_command",
        json!({ "pet_id": 1, "price": 350.0, "request_id": REQUEST_ID }),
    ));
    assert_eq!(again["changes"], commanded["changes"]);
}

#[test]
fn preview_does_not_spend_an_idempotency_key_or_start_a_process() {
    // P2, P3, P4: after a preview, the real call with the same key is a first
    // call — it sells the pet, claims the key, requests the process and
    // journals the event.
    let s = served("mcp_supervision_preview_key");
    let arguments = json!({ "pet_id": 1, "price": 350.0, "request_id": REQUEST_ID });
    let before = side_effects(&s);
    previewed(&preview(&s, "sell_pet_command", arguments.clone()));
    assert_eq!(side_effects(&s), before);

    let made = call_tool(&s, "clerk", "alice", "sell_pet_command", arguments);
    assert_eq!(made["isError"], json!(false), "{made}");
    assert_eq!(
        made["structuredContent"],
        json!({ "sell_pet": { "pet_id": 1, "status": "sold" } })
    );
    assert_eq!(pets(&s)[0].3, "sold", "the real call is not a replay");
    let after = side_effects(&s);
    assert_eq!(after[1], before[1] + 1, "the real call claims the key");
    assert_eq!(
        after[2],
        before[2] + 1,
        "the real call requests the process"
    );
    assert!(after[4] > before[4], "the real call journals the event");
}

#[test]
fn preview_sends_no_notification() {
    // P5: a deployment's trigger notifies on every change of a pet. The
    // preview changes Rex, then the real call sells Bella. The first
    // notification the listener receives is Bella's: nothing was sent for
    // Rex, because Postgres delivers a notification only when the
    // transaction that sent it commits.
    let s = served("mcp_supervision_preview_notify");
    let mut listener = database(&s);
    listener
        .batch_execute("LISTEN pet_changed")
        .expect("listen for pet changes");
    previewed(&preview(
        &s,
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rexy" } }),
    ));
    let made = call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_command",
        json!({ "pet_id": 2, "price": 420.0, "request_id": REQUEST_ID }),
    );
    assert_eq!(made["isError"], json!(false), "{made}");
    use postgres::fallible_iterator::FallibleIterator;
    let mut notifications = listener.notifications();
    let first = notifications
        .timeout_iter(std::time::Duration::from_secs(30))
        .next()
        .expect("read a notification")
        .expect("the real call's notification arrives");
    assert_eq!(first.channel(), "pet_changed");
    assert_eq!(first.payload(), "2");
}

#[test]
fn preview_advances_a_sequence_and_says_so() {
    // P6: an audit row's id is drawn from a sequence. The preview's insert
    // drew one, and Postgres does not give it back: the next real row's id
    // is one more than it would have been. The tool's description says so.
    let s = served("mcp_supervision_preview_sequence");
    let last: i32 = database(&s)
        .query_one("SELECT max(id) FROM audit", &[])
        .expect("read the last audit id")
        .get(0);
    previewed(&preview(
        &s,
        "pets_insert",
        json!({ "objects": [{ "id": 4, "name": "Kit", "price": 80, "status": "available" }] }),
    ));
    let made = call_tool(
        &s,
        "clerk",
        "alice",
        "pets_insert",
        json!({ "objects": [{ "id": 5, "name": "Max", "price": 90, "status": "available" }] }),
    );
    assert_eq!(made["isError"], json!(false), "{made}");
    let next: i32 = database(&s)
        .query_one("SELECT max(id) FROM audit", &[])
        .expect("read the next audit id")
        .get(0);
    assert_eq!(next, last + 2);
}

#[test]
fn preview_runs_as_the_caller_under_its_row_filter() {
    // Shadow is bob's: alice's update permission does not reach it, in a
    // preview as in a call.
    let s = served("mcp_supervision_preview_filter");
    let updated = previewed(&preview(
        &s,
        "pets_update",
        json!({ "where": { "id": { "_eq": 3 } }, "set": { "name": "Shade" }, "returning": ["id"] }),
    ));
    assert_eq!(
        updated["result"],
        json!({ "affected_rows": 0, "returning": [] })
    );
    assert_eq!(updated["changes"], json!([]));
}

#[test]
fn preview_refusals_say_why() {
    let handler = std::net::TcpListener::bind("127.0.0.1:0").expect("bind the action handler");
    handler
        .set_nonblocking(true)
        .expect("a handler that never blocks the test");
    let s = served("mcp_supervision_preview_refusals");
    s.edit_metadata(|metadata| {
        metadata.actions[0].definition.handler =
            Some(format!("http://{}/notify", handler.local_addr().unwrap()));
    });
    let message = |tool: &str, arguments: Json| refusal(&preview(&s, tool, arguments));

    assert_eq!(
        message("pets_lookup", json!({})),
        "tool `pets_lookup` only reads; call it instead of previewing it"
    );
    assert_eq!(
        message("pets_search", json!({})),
        "tool `pets_search` only reads; call it instead of previewing it"
    );
    // P8: refused before anything runs — the handler is never called.
    assert_eq!(
        message("notify_vendor", json!({ "pet_id": 1 })),
        "tool `notify_vendor` runs an action, which calls a handler outside the database; it cannot be previewed"
    );
    assert!(
        matches!(handler.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
        "the action's handler was called"
    );
    // Unknown and unpublished are one sentence.
    assert_eq!(
        message("pets_audit_lookup", json!({})),
        "tool `pets_audit_lookup` is not published to role `clerk`"
    );
    assert_eq!(
        message("no_such_tool", json!({})),
        "tool `no_such_tool` is not published to role `clerk`"
    );
    assert_eq!(
        refusal(&call_tool(
            &s,
            "auditor",
            "carol",
            "preview_call",
            json!({ "tool": "pets_insert" })
        )),
        "tool is not available for this role"
    );
    assert_eq!(
        message("query_cube", json!({})),
        "tool `query_cube` is one of the engine's own tools and cannot be previewed"
    );
    assert_eq!(
        message("preview_call", json!({})),
        "tool `preview_call` is one of the engine's own tools and cannot be previewed"
    );
    assert_eq!(
        refusal(&call_tool(
            &s,
            "clerk",
            "alice",
            "preview_call",
            json!({ "tool": "" })
        )),
        "tool must be a non-empty string"
    );
    assert_eq!(
        refusal(&call_tool(
            &s,
            "clerk",
            "alice",
            "preview_call",
            json!({ "arguments": {} })
        )),
        "tool must be a non-empty string"
    );
    assert_eq!(
        refusal(&call_tool(
            &s,
            "clerk",
            "alice",
            "preview_call",
            json!({ "tool": "pets_insert", "role": "manager" })
        )),
        "unknown argument"
    );
    // The tool's own argument check, with its own sentence.
    assert_eq!(
        message("pets_insert", json!({ "rows": [] })),
        refusal(&call_tool(
            &s,
            "clerk",
            "alice",
            "pets_insert",
            json!({ "rows": [] })
        ))
    );
    // A call that would fail, failing.
    let failed = preview(
        &s,
        "pets_insert",
        json!({ "objects": [{ "id": 1, "name": "Rex again", "price": 1, "status": "available" }] }),
    );
    assert_eq!(refusal(&failed), "the call would fail");
    assert_eq!(
        failed["structuredContent"]["errors"][0]["extensions"]["code"],
        json!("constraint-violation"),
        "{failed}"
    );
    // A condition that cannot read its argument refuses, as the call will.
    assert_eq!(
        message("sell_pet_tool", json!({ "id": 2, "price": "420.00" })),
        "argument `price` cannot be read by approval rule `sale_needs_a_manager`: it must be decimal. Nothing was done."
    );
    assert_eq!(
        message("sell_pet_tool", json!({ "id": 2 })),
        "argument `price` is required by approval rule `sale_needs_a_manager`. Nothing was done."
    );
}

// ------------------------------------------------------- a supervised call

/// A request as `role` with `headers` added: what a token or a hook may say
/// besides the role and the person.
#[track_caller]
fn call_tool_with(
    s: &donat_conformance::Running,
    headers: &[(&str, &str)],
    name: &str,
    arguments: Json,
) -> Json {
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let (status, response) = s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        }),
        &headers,
    );
    assert_eq!(status, 200, "{response}");
    assert!(response.get("error").is_none(), "{response}");
    response["result"].clone()
}

/// The same call made `n` times at once, each on its own connection, as
/// `role`/`subject`: the JSON-RPC `result` of each.
fn call_concurrently(
    s: &donat_conformance::Running,
    n: usize,
    role: &str,
    subject: &str,
    name: &str,
    arguments: Json,
) -> Vec<Json> {
    let url = format!("{}/mcp", s.base_url());
    let barrier = std::sync::Barrier::new(n);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..n)
            .map(|_| {
                let (url, barrier, arguments) = (&url, &barrier, arguments.clone());
                scope.spawn(move || {
                    let client = reqwest::blocking::Client::builder()
                        .timeout(std::time::Duration::from_secs(60))
                        .build()
                        .expect("an HTTP client");
                    let request = client
                        .post(url)
                        .header("Accept", "application/json, text/event-stream")
                        .header("MCP-Protocol-Version", "2025-06-18")
                        .header("X-Donat-Role", role)
                        .header("X-Donat-User-Id", subject)
                        .json(&json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "tools/call",
                            "params": { "name": name, "arguments": arguments }
                        }));
                    barrier.wait();
                    let response: Json = request
                        .send()
                        .expect("a tools/call request")
                        .json()
                        .expect("a JSON-RPC response");
                    response["result"].clone()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("a caller thread"))
            .collect()
    })
}

/// One row of `donat.approval_request`, as the tests read it.
#[derive(Debug, Clone, PartialEq)]
struct Request {
    id: String,
    tool: String,
    arguments: Json,
    requester_role: String,
    requester_subject: String,
    tenant: String,
    session: Json,
    status: String,
}

/// Every request kept, oldest first.
fn requests(s: &donat_conformance::Running) -> Vec<Request> {
    database(s)
        .query(
            "SELECT id::text, tool, arguments, requester_role, requester_subject, tenant, \
                    session_json, status \
               FROM donat.approval_request ORDER BY created_at, id",
            &[],
        )
        .expect("read the requests")
        .iter()
        .map(|row| Request {
            id: row.get(0),
            tool: row.get(1),
            arguments: row.get(2),
            requester_role: row.get(3),
            requester_subject: row.get(4),
            tenant: row.get(5),
            session: row.get(6),
            status: row.get(7),
        })
        .collect()
}

/// The `approval` of a call that waits, after checking the envelope says so
/// in a sentence of its own.
#[track_caller]
fn waiting(result: &Json) -> Json {
    assert_eq!(result["isError"], json!(false), "{result}");
    let approval = result["structuredContent"]["approval"].clone();
    let id = approval["id"]
        .as_str()
        .unwrap_or_else(|| panic!("an id: {result}"));
    let expires_at = approval["expires_at"]
        .as_str()
        .unwrap_or_else(|| panic!("a time: {result}"));
    let by = approval["by"]
        .as_array()
        .expect("approvers")
        .iter()
        .map(|role| role.as_str().expect("a role"))
        .collect::<Vec<_>>()
        .join(" or ");
    assert_eq!(
        result["content"],
        json!([{ "type": "text", "text": format!(
            "This call was not made. It needs approval by {by} and waits as request {id} until {expires_at}. Tell the user; call list_my_calls to see whether it was approved and what it returned."
        ) }]),
        "{result}"
    );
    assert_eq!(approval["status"], json!("pending"), "{result}");
    approval
}

const CONDITION: &str = "the pet is sold at 400 dollars or more";

#[test]
fn a_call_under_the_threshold_runs_at_once() {
    let s = served("mcp_supervision_under");
    let made = call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 1, "price": 350 }),
    );
    assert_eq!(made["isError"], json!(false), "{made}");
    assert_eq!(
        made["structuredContent"]["update_pet_by_pk"]["status"],
        json!("sold"),
        "{made}"
    );
    // Just under 400.00 is under it.
    let made = call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 399.99 }),
    );
    assert_eq!(made["isError"], json!(false), "{made}");
    let pets = pets(&s);
    assert_eq!((pets[0].2.as_str(), pets[0].3.as_str()), ("350.00", "sold"));
    assert_eq!((pets[1].2.as_str(), pets[1].3.as_str()), ("399.99", "sold"));
    assert_eq!(requests(&s), vec![], "nothing waits");
}

#[test]
fn a_call_over_the_threshold_waits_and_writes_nothing() {
    let s = served("mcp_supervision_over");
    let pets_before = pets(&s);
    let effects_before = side_effects(&s);

    let approval = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    assert_eq!(approval["by"], json!(["manager"]));
    assert_eq!(approval["condition"], json!(CONDITION));
    let expires_at = approval["expires_at"].as_str().expect("a time");
    assert_eq!(
        expires_at.len(),
        "2026-12-06T10:00:00Z".len(),
        "{expires_at}"
    );
    assert!(expires_at.ends_with('Z'), "{expires_at}");

    assert_eq!(pets(&s), pets_before, "the pet is not sold");
    assert_eq!(side_effects(&s), effects_before, "nothing ran");
    let kept = requests(&s);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].id, approval["id"].as_str().unwrap());
    assert_eq!(kept[0].tool, "sell_pet_tool");
    assert_eq!(kept[0].arguments, json!({ "id": 2, "price": 420 }));
    assert_eq!(
        (
            kept[0].requester_role.as_str(),
            kept[0].requester_subject.as_str()
        ),
        ("clerk", "alice")
    );
    assert_eq!(kept[0].tenant, "");
    assert_eq!(kept[0].status, "pending");
    // Seven days, and the time the agent is told is the time kept.
    let (days, told): (bool, String) = database(&s)
        .query_one(
            "SELECT expires_at - created_at = interval '7 days', \
                    to_char(expires_at at time zone 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') \
               FROM donat.approval_request",
            &[],
        )
        .map(|row| (row.get(0), row.get(1)))
        .expect("read the expiry");
    assert!(days);
    assert_eq!(told, expires_at);

    // Exactly 400.00 is "400 dollars or more".
    waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 1, "price": 400.00 }),
    ));
    assert_eq!(pets(&s), pets_before);
}

#[test]
fn every_call_of_a_table_tool_without_a_condition_waits() {
    let s = served("mcp_supervision_table_waits");
    let before = pets(&s);
    let approval = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rexy" } }),
    ));
    assert_eq!(approval["by"], json!(["manager"]));
    assert_eq!(approval["condition"], Json::Null);
    assert_eq!(pets(&s), before);
    assert_eq!(
        requests(&s)[0].arguments,
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rexy" } })
    );
}

#[test]
fn a_request_keeps_the_session_that_asked_and_no_role_selector() {
    // S1: the role is kept as the one the session acts in; the person and
    // every other variable as the session said them; nothing that selects a
    // role is kept.
    let s = served("mcp_supervision_session");
    waiting(&call_tool_with(
        &s,
        &[
            ("X-Donat-Role", "clerk"),
            ("X-Hasura-Role", "clerk"),
            ("X-Donat-Allowed-Roles", "{clerk,manager}"),
            ("X-Hasura-Allowed-Roles", "{clerk,manager}"),
            ("X-Donat-Default-Role", "clerk"),
            ("X-Hasura-Default-Role", "clerk"),
            ("X-Donat-User-Id", "alice"),
            ("X-Donat-Desk", "front"),
        ],
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    let kept = requests(&s);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].requester_role, "clerk");
    assert_eq!(kept[0].requester_subject, "alice");
    assert_eq!(
        kept[0].session,
        json!({ "x-donat-user-id": "alice", "x-donat-desk": "front" })
    );
}

#[test]
fn a_request_without_a_subject_is_refused_and_writes_nothing() {
    let s = served("mcp_supervision_nobody");
    let before = pets(&s);
    let refused = call_tool_with(
        &s,
        &[("X-Donat-Role", "clerk")],
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    );
    assert_eq!(
        refusal(&refused),
        "this call needs approval, and a request for approval belongs to a person: the request carries no x-donat-user-id. Nothing was done."
    );
    assert_eq!(pets(&s), before);
    assert_eq!(requests(&s), vec![]);
}

#[test]
fn a_call_the_planner_refuses_is_refused_and_not_kept() {
    // The approver must never be asked about a call that could not run: a
    // call the planner refuses is refused exactly as it always was.
    let s = served("mcp_supervision_unplannable");
    let refused = call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "price": 420 }),
    );
    assert_eq!(refusal(&refused), "graphql error");
    assert!(
        refused["structuredContent"]["errors"][0]["message"].is_string(),
        "the planner's own errors: {refused}"
    );
    // clerk may not set a pet's owner: refused by the table tool's own check,
    // before anything is asked of anyone.
    let refused = call_tool(
        &s,
        "clerk",
        "alice",
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "owner": "bob" } }),
    );
    assert_eq!(refusal(&refused), "'set' contains non-writable column");
    assert_eq!(requests(&s), vec![]);
}

#[test]
fn a_condition_that_cannot_read_its_argument_refuses_the_call() {
    // S11: a price sent as a string is not a decimal. The call is neither
    // kept nor made — never let through as if no approval were needed.
    let s = served("mcp_supervision_unreadable");
    let before = pets(&s);
    assert_eq!(
        refusal(&call_tool(
            &s,
            "clerk",
            "alice",
            "sell_pet_tool",
            json!({ "id": 2, "price": "420.00" }),
        )),
        "argument `price` cannot be read by approval rule `sale_needs_a_manager`: it must be decimal. Nothing was done."
    );
    assert_eq!(
        refusal(&call_tool(
            &s,
            "clerk",
            "alice",
            "sell_pet_tool",
            json!({ "id": 2 }),
        )),
        "argument `price` is required by approval rule `sale_needs_a_manager`. Nothing was done."
    );
    assert_eq!(pets(&s), before);
    assert_eq!(requests(&s), vec![]);
}

#[test]
fn the_same_call_twice_is_one_request() {
    let s = served("mcp_supervision_twice");
    let first = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    // The same arguments in another order are the same call.
    let again = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "price": 420, "id": 2 }),
    ));
    assert_eq!(again, first);
    // Another person's same call, and the same person's other call, are
    // requests of their own.
    let bob = waiting(&call_tool(
        &s,
        "clerk",
        "bob",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    assert_ne!(bob["id"], first["id"]);
    let other = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 450 }),
    ));
    assert_ne!(other["id"], first["id"]);
    assert_eq!(requests(&s).len(), 3);

    // A request that lapsed no longer waits: the same call is a new one.
    database(&s)
        .execute(
            "UPDATE donat.approval_request SET created_at = now() - interval '8 days', \
                    expires_at = now() - interval '1 day' WHERE id = $1::text::uuid",
            &[&first["id"].as_str().unwrap()],
        )
        .expect("backdate the first request");
    let renewed = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    assert_ne!(renewed["id"], first["id"]);
    let statuses: Vec<(String, String)> = requests(&s)
        .into_iter()
        .map(|request| (request.id, request.status))
        .collect();
    assert!(statuses.contains(&(
        first["id"].as_str().unwrap().to_string(),
        "expired".to_string()
    )));
    assert!(statuses.contains(&(
        renewed["id"].as_str().unwrap().to_string(),
        "pending".to_string()
    )));
}

#[test]
fn two_concurrent_first_requests_make_one() {
    // S19 under concurrency: eight first requests of one call at once are one
    // request, and every caller is told its id.
    let s = served("mcp_supervision_concurrent_requests");
    let results = call_concurrently(
        &s,
        8,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    );
    let ids: std::collections::BTreeSet<String> = results
        .iter()
        .map(|result| waiting(result)["id"].as_str().expect("an id").to_string())
        .collect();
    assert_eq!(ids.len(), 1, "{results:#?}");
    let kept = requests(&s);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(Some(&kept[0].id), ids.iter().next());
}

#[test]
fn tools_list_says_which_calls_wait() {
    let s = served("mcp_supervision_tools_list");
    let (status, response) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
        &as_person("clerk", "alice"),
    );
    assert_eq!(status, 200, "{response}");
    let description = |name: &str| {
        response["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name} is listed: {response}"))["description"]
            .clone()
    };
    assert_eq!(
        description("sell_pet_tool"),
        json!(
            "Sell one pet at a price. A call waits for approval by manager when the pet is sold at 400 dollars or more; it then returns a request id instead of a result."
        )
    );
    assert_eq!(
        description("pets_update"),
        json!(
            "Change pets. Every call waits for approval by manager; it returns a request id instead of a result."
        )
    );
    // Every other tool is described exactly as the deployment wrote it.
    assert_eq!(description("pets_insert"), json!("Add a pet."));
    assert_eq!(
        description("sell_pet_command"),
        json!("Sell one pet by command.")
    );
}

#[test]
fn a_decimal_argument_is_compared_with_a_numeric_column_in_a_guard() {
    // Spec 014 §3.5 left unverified that a command's `decimal!` argument binds
    // to a `decimal!` rule parameter beside a `numeric(10,2)` step column. It
    // does: Bella, listed at 420.00, sells at 420 and at 420.00, and a sale at
    // any other price is refused by the guard and changes nothing.
    let s = served("mcp_supervision_decimal_guard");
    let sell = |pet: i32, price: &str| {
        let (status, response) = s.post(
            "/v1/graphql",
            &json!({ "query": format!(
                "mutation {{ mark_pet_sold(pet_id: {pet}, price: {price}) {{ pet_id status }} }}"
            ) }),
            &as_person("clerk", "alice"),
        );
        assert_eq!(status, 200, "{response}");
        response
    };
    let refused = sell(2, "419.99");
    assert!(refused.get("errors").is_some(), "{refused}");
    assert_eq!(pets(&s)[1].3, "available");
    let sold = sell(2, "420.00");
    assert_eq!(
        sold["data"]["mark_pet_sold"],
        json!({ "pet_id": 2, "status": "sold" }),
        "{sold}"
    );
    let sold = sell(1, "350");
    assert_eq!(
        sold["data"]["mark_pet_sold"],
        json!({ "pet_id": 1, "status": "sold" }),
        "{sold}"
    );
}

// ------------------------------------------------------------ list_my_calls

/// `list_my_calls` as `role`/`subject` with `arguments`: the JSON-RPC result.
#[track_caller]
fn my_calls(s: &donat_conformance::Running, role: &str, subject: &str, arguments: Json) -> Json {
    call_tool(s, role, subject, "list_my_calls", arguments)
}

/// The calls a `list_my_calls` that succeeded lists.
#[track_caller]
fn listed(result: &Json) -> Vec<Json> {
    assert_eq!(result["isError"], json!(false), "{result}");
    result["structuredContent"]["calls"]
        .as_array()
        .unwrap_or_else(|| panic!("a list of calls: {result}"))
        .clone()
}

#[test]
fn list_my_calls_is_the_callers_own() {
    // S20: a person sees the calls they asked at this desk, newest first, and
    // nobody else's.
    let s = served("mcp_supervision_my_calls");
    let first = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    let second = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rexy" } }),
    ));
    let bobs = waiting(&call_tool(
        &s,
        "clerk",
        "bob",
        "sell_pet_tool",
        json!({ "id": 3, "price": 500 }),
    ));

    let mine = listed(&my_calls(&s, "clerk", "alice", json!({})));
    assert_eq!(mine.len(), 2, "{mine:#?}");
    assert_eq!(mine[0]["id"], second["id"], "newest first");
    assert_eq!(mine[1]["id"], first["id"]);
    let call = &mine[1];
    assert_eq!(call["tool"], json!("sell_pet_tool"));
    assert_eq!(call["arguments"], json!({ "id": 2, "price": 420 }));
    assert_eq!(call["status"], json!("pending"));
    assert_eq!(call["expires_at"], first["expires_at"]);
    let requested_at = call["requested_at"].as_str().expect("a time");
    assert!(
        requested_at.ends_with('Z') && requested_at.len() == 20,
        "{requested_at}"
    );
    for empty in ["decided_at", "decided_by", "rejection", "result", "error"] {
        assert_eq!(call[empty], Json::Null, "{empty}: {call}");
    }
    assert!(call.get("result_omitted").is_none(), "{call}");
    let mut keys = call.as_object().expect("a call").keys().collect::<Vec<_>>();
    keys.sort();
    assert_eq!(
        keys,
        [
            "arguments",
            "decided_at",
            "decided_by",
            "error",
            "expires_at",
            "id",
            "rejection",
            "requested_at",
            "result",
            "status",
            "tool"
        ]
    );

    // Bob sees his; alice's are not his.
    let his = listed(&my_calls(&s, "clerk", "bob", json!({})));
    assert_eq!(his.len(), 1);
    assert_eq!(his[0]["id"], bobs["id"]);
    // One call by id, and an id that is somebody else's is no call of hers.
    let one = listed(&my_calls(
        &s,
        "clerk",
        "alice",
        json!({ "id": first["id"] }),
    ));
    assert_eq!(one.len(), 1);
    assert_eq!(one[0]["id"], first["id"]);
    assert_eq!(
        listed(&my_calls(&s, "clerk", "alice", json!({ "id": bobs["id"] }))),
        Vec::<Json>::new()
    );
    // By status, and at most `limit`.
    assert_eq!(
        listed(&my_calls(
            &s,
            "clerk",
            "alice",
            json!({ "status": "pending", "limit": 1 })
        ))
        .len(),
        1
    );
    assert_eq!(
        listed(&my_calls(
            &s,
            "clerk",
            "alice",
            json!({ "status": "executed" })
        )),
        Vec::<Json>::new()
    );
}

#[test]
fn list_my_calls_shows_a_lapsed_request_as_expired() {
    // A request past its expiry is expired whether or not anything swept it.
    let s = served("mcp_supervision_my_lapsed");
    let request = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    database(&s)
        .execute(
            "UPDATE donat.approval_request SET created_at = now() - interval '8 days', \
                    expires_at = now() - interval '1 day'",
            &[],
        )
        .expect("backdate the request");
    let mine = listed(&my_calls(&s, "clerk", "alice", json!({})));
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0]["id"], request["id"]);
    assert_eq!(mine[0]["status"], json!("expired"));
    assert_eq!(
        listed(&my_calls(
            &s,
            "clerk",
            "alice",
            json!({ "status": "expired" })
        ))
        .len(),
        1
    );
    assert_eq!(
        listed(&my_calls(
            &s,
            "clerk",
            "alice",
            json!({ "status": "pending" })
        )),
        Vec::<Json>::new()
    );
    assert_eq!(requests(&s)[0].status, "pending", "nothing was written");
}

#[test]
fn list_my_calls_refusals_say_why() {
    let s = served("mcp_supervision_my_refusals");
    let message = |role: &str, arguments: Json| refusal(&my_calls(&s, role, "alice", arguments));
    // Neither the auditor nor the manager is published a supervised tool.
    assert_eq!(
        message("auditor", json!({})),
        "tool is not available for this role"
    );
    assert_eq!(
        message("manager", json!({})),
        "tool is not available for this role"
    );
    assert_eq!(
        message("clerk", json!({ "who": "bob" })),
        "unknown argument"
    );
    assert_eq!(
        message("clerk", json!({ "id": "seven" })),
        "id must be a UUID"
    );
    assert_eq!(message("clerk", json!({ "id": 7 })), "id must be a UUID");
    assert_eq!(
        message("clerk", json!({ "status": "done" })),
        "status must be one of pending, executed, rejected, failed, expired"
    );
    for limit in [json!(0), json!(201), json!(1.5), json!("10")] {
        assert_eq!(
            message("clerk", json!({ "limit": limit })),
            "limit must be an integer from 1 to 200"
        );
    }
    assert_eq!(
        refusal(&call_tool_with(
            &s,
            &[("X-Donat-Role", "clerk")],
            "list_my_calls",
            json!({})
        )),
        "list_my_calls needs to know who is asking: the request carries no x-donat-user-id"
    );
}

#[test]
fn tools_list_lists_list_my_calls_to_who_may_ask() {
    let s = served("mcp_supervision_my_calls_listed");
    let names = |role: &str| {
        let (status, response) = s.post(
            "/mcp",
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
            &as_person(role, "someone"),
        );
        assert_eq!(status, 200, "{response}");
        response["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .map(|tool| tool["name"].as_str().expect("a name").to_string())
            .collect::<Vec<_>>()
    };
    let clerk = names("clerk");
    assert_eq!(
        &clerk[..3],
        ["preview_call", "list_my_calls", "sell_pet_tool"]
    );
    assert!(!names("auditor").contains(&"list_my_calls".to_string()));
}
