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
